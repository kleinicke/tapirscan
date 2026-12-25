// tapirscan/camera in real browsers: installed Google Chrome (set CHROME_PATH for
// another Chromium) and Playwright's WebKit when it is installed. Cameras are faked: Chrome's fake device, or a canvas stream of
// the test barcode returned by a replaced getUserMedia.
import { test, before, after, describe } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { webkit } from "playwright-core";
import { contentType, launchChrome, serve } from "./harness.mjs";

const root = new URL("../", import.meta.url);
let server, origin;

before(async () => {
  server = await serve(async (path, response) => {
    if (path === "/") {
      response
        .writeHead(200, { "content-type": "text/html" })
        .end("<!doctype html><title>t</title><video></video>");
      return;
    }
    const body = await readFile(new URL(`.${path}`, root));
    response.writeHead(200, { "content-type": contentType(path) }).end(body);
  });
  origin = server.origin;
});

after(() => server?.close());

/** Page setup: the fixture as a redrawn canvas and a getUserMedia that streams it. */
async function preparePage(page) {
  await page.goto(`${origin}/`);
  await page.evaluate(async () => {
    const { fixture } = await import("/test/fixtures.mjs");
    const { text, image } = fixture();
    const canvas = document.createElement("canvas");
    canvas.width = image.width;
    canvas.height = image.height;
    const rgba = new Uint8ClampedArray(image.width * image.height * 4);
    image.data.forEach((value, i) =>
      rgba.fill(value, i * 4, i * 4 + 3).fill(255, i * 4 + 3, i * 4 + 4),
    );
    const pixels = new ImageData(rgba, image.width);
    // A canvas stream emits frames only while the canvas is redrawn.
    setInterval(() => canvas.getContext("2d").putImageData(pixels, 0, 0), 30);
    const log = { requests: [], streams: [] };
    let delay = 0;
    const fake = async (constraints) => {
      log.requests.push(constraints);
      if (delay) await new Promise((resolve) => setTimeout(resolve, delay));
      const stream = canvas.captureStream(30);
      log.streams.push(stream);
      return stream;
    };
    Object.defineProperty(navigator, "mediaDevices", {
      configurable: true,
      value: {
        getUserMedia: fake,
        enumerateDevices: async () => [
          { kind: "audioinput", deviceId: "mic" },
          { kind: "videoinput", deviceId: "back" },
        ],
      },
    });
    globalThis.t = {
      text,
      log,

      setDelay(ms) {
        delay = ms;
      },
      video: document.querySelector("video"),
      camera: await import("/dist/camera.js"),
      browser: await import("/dist/browser.js"),
      /** Resolve with the first scan result that `accept`s, or reject after `ms`. */
      until(register, accept, ms = 15000) {
        return new Promise((resolve, reject) => {
          const timer = setTimeout(() => reject(new Error("timed out")), ms);
          register((result) => {
            if (accept(result)) {
              clearTimeout(timer);
              resolve(result);
            }
          });
        });
      },
      live: (stream) => stream.getTracks().some((track) => track.readyState === "live"),
      sleep: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
      /**
       * Resolve once `condition()` holds, or reject after `ms`. Use it instead of a fixed
       * sleep for anything that must happen; slow runners need an unknown time.
       */
      async waitFor(condition, what, ms = 15000) {
        // Not performance.now(), which tests may replace.
        const deadline = Date.now() + ms;
        while (!condition()) {
          if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}`);
          await new Promise((resolve) => setTimeout(resolve, 10));
        }
      },
      /** Fake a page visibility change; "visible" restores the real state. */
      setVisibility(state) {
        if (state === "visible") delete document.visibilityState;
        else
          Object.defineProperty(document, "visibilityState", { configurable: true, value: state });
        document.dispatchEvent(new Event("visibilitychange"));
      },
    };
  });
}

const browsers = [
  [
    "Chrome",
    () =>
      launchChrome({
        args: ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream"],
      }),
  ],
  ["WebKit", () => webkit.launch()],
];

for (const [name, launch] of browsers) {
  describe(`camera in ${name}`, () => {
    let browser, page, skip;
    before(async () => {
      try {
        browser = await launch();
      } catch (error) {
        if (name === "Chrome") throw error;
        skip = `${name} is not installed: ${error.message.split("\n")[0]}`;
        return;
      }
      page = await browser.newPage();
      page.on("pageerror", (error) => console.error(error));
      await preparePage(page);
    });
    after(() => browser?.close());

    test("scans a live stream and stops cleanly", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video, log, until, live } = globalThis.t;
        const scanner = new browser.Scanner({ formats: ["EAN13"] });
        let onScan;
        const errors = [];
        const controller = new camera.CameraScanner(video, scanner, {
          onScan: (result) => onScan?.(result),
          onError: (error) => errors.push(error.message),
        });
        const found = until(
          (callback) => (onScan = callback),
          (result) => result.barcodes.length > 0,
        );
        const started = await controller.start();
        const result = await found;
        const running = controller.running;
        const hadTrack = controller.track?.readyState === "live";
        controller.stop();
        // Nothing arrives after stop, even from a scan that was in flight.
        let late = 0;
        onScan = () => late++;
        await new Promise((resolve) => setTimeout(resolve, 400));
        scanner.dispose();
        return {
          values: result.values,
          started,
          running,
          hadTrack,
          stoppedRunning: controller.running,
          released: !live(log.streams[0]) && video.srcObject === null,
          late,
          errors,
          constraints: log.requests[0].video,
        };
      });
      assert.deepEqual(outcome.values, [await page.evaluate(() => globalThis.t.text)]);
      assert.deepEqual(
        [
          outcome.started,
          outcome.running,
          outcome.hadTrack,
          outcome.stoppedRunning,
          outcome.released,
        ],
        [true, true, true, false, true],
      );
      assert.equal(outcome.late, 0);
      assert.deepEqual(outcome.errors, []);
      assert.deepEqual(outcome.constraints.facingMode, { ideal: "environment" });
    });

    test("releases a camera granted after stop", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video, log, setDelay, live } = globalThis.t;
        const scanner = new browser.Scanner();
        const controller = new camera.CameraScanner(video, scanner);
        const before = log.streams.length;
        setDelay(300);
        const starting = controller.start();
        controller.stop();
        const started = await starting;
        setDelay(0);
        scanner.dispose();
        const stream = log.streams[before];
        return {
          started,
          granted: Boolean(stream),
          live: stream && live(stream),
          track: controller.track,
        };
      });
      assert.deepEqual(outcome, { started: false, granted: true, live: false, track: undefined });
    });

    test("switching cameras releases the old stream first", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video, log, live } = globalThis.t;
        const scanner = new browser.Scanner();
        const controller = new camera.CameraScanner(video, scanner);
        await controller.start();
        const first = log.streams.at(-1);
        await controller.start({ deviceId: "back-2" });
        const second = log.streams.at(-1);
        const result = {
          firstLive: live(first),
          secondLive: live(second),
          constraints: log.requests.at(-1).video.deviceId,
        };
        controller.stop();
        scanner.dispose();
        return result;
      });
      assert.deepEqual(outcome, {
        firstLive: false,
        secondLive: true,
        constraints: { exact: "back-2" },
      });
    });

    test("a disposed scanner or ended camera stops scanning with onError", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video, log, live } = globalThis.t;
        const run = async (fail) => {
          const scanner = new browser.Scanner();
          const failed = new Promise((resolve) => {
            const controller = new camera.CameraScanner(video, scanner, {
              onError: (error) => resolve({ message: error.message, controller }),
            });
            controller.start().then(() => fail(scanner, controller));
          });
          const { message, controller } = await failed;
          scanner.dispose();
          return { message, running: controller.running, live: live(log.streams.at(-1)) };
        };
        return {
          disposed: await run((scanner) => scanner.dispose()),
          // A track's ended event fires for ends the page did not request.
          ended: await run((scanner, controller) =>
            controller.track.dispatchEvent(new Event("ended")),
          ),
        };
      });
      assert.deepEqual(outcome.disposed, {
        message: "Scanner was disposed",
        running: false,
        live: false,
      });
      assert.deepEqual(outcome.ended, {
        message: "The camera stopped",
        running: false,
        live: false,
      });
    });

    test("a failed scan is skipped; three in a row stop scanning", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, video } = globalThis.t;
        const empty = { barcodes: [], values: [], best: undefined };
        // Fails the scans listed in `failing` (1-based), succeeds otherwise.
        const run = (failing) =>
          new Promise((resolve) => {
            let scans = 0;
            const scanner = {
              scan: async () => {
                scans++;
                if (failing.includes(scans)) throw new Error(`scan ${scans} failed`);
                return empty;
              },
            };
            let results = 0;
            const controller = new camera.CameraScanner(video, scanner, {
              onScan: () => {
                if (++results === 3) {
                  controller.stop();
                  resolve({ scans, results });
                }
              },
              onError: (error) => resolve({ scans, results, error: error.message }),
            });
            void controller.start();
          });
        return { recovers: await run([1, 2, 4]), stops: await run([2, 3, 4]) };
      });
      assert.deepEqual(outcome, {
        recovers: { scans: 6, results: 3 },
        stops: { scans: 4, results: 1, error: "scan 4 failed" },
      });
    });

    test("pauses while the page is hidden and resumes when shown", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video, log, until, live, setVisibility } = globalThis.t;
        const scanner = new browser.Scanner();
        let onScan;
        const controller = new camera.CameraScanner(video, scanner, {
          onScan: (result) => onScan?.(result),
        });
        await controller.start();
        const first = log.streams.at(-1);
        setVisibility("hidden");
        const hidden = { live: live(first), running: controller.running, track: controller.track };
        const resumed = until(
          (callback) => (onScan = callback),
          (result) => result.barcodes.length > 0,
        );
        setVisibility("visible");
        await resumed;
        const second = log.streams.at(-1);
        controller.stop();
        scanner.dispose();
        return { hidden, reopened: second !== first, secondReleased: !live(second) };
      });
      assert.deepEqual(outcome, {
        hidden: { live: false, running: true, track: undefined },
        reopened: true,
        secondReleased: true,
      });
    });

    test("start rejects when the camera is refused, without leaving it running", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video } = globalThis.t;
        const scanner = new browser.Scanner();
        const saved = navigator.mediaDevices;
        Object.defineProperty(navigator, "mediaDevices", {
          configurable: true,
          value: {
            getUserMedia: () =>
              Promise.reject(new DOMException("Permission denied", "NotAllowedError")),
          },
        });
        const controller = new camera.CameraScanner(video, scanner);
        let error;
        await controller.start().catch((cause) => (error = cause.name));
        Object.defineProperty(navigator, "mediaDevices", { configurable: true, value: saved });
        scanner.dispose();
        return { error, running: controller.running };
      });
      assert.deepEqual(outcome, { error: "NotAllowedError", running: false });
    });

    test("start while hidden waits until the page is shown", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video, log, live, setVisibility, waitFor } = globalThis.t;
        const scanner = new browser.Scanner();
        const controller = new camera.CameraScanner(video, scanner);
        const before = log.streams.length;
        Object.defineProperty(document, "visibilityState", { configurable: true, value: "hidden" });
        const started = await controller.start();
        const whileHidden = log.streams.length - before;
        setVisibility("visible");
        await waitFor(() => controller.track?.readyState === "live", "the camera to open");
        const opened = log.streams.length - before === 1 && live(log.streams.at(-1));
        controller.stop();
        scanner.dispose();
        return { started, whileHidden, running: controller.running, opened };
      });
      assert.deepEqual(outcome, { started: false, whileHidden: 0, running: false, opened: true });
    });

    test("pauseWhenHidden: false keeps the camera open", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video, log, live, setVisibility } = globalThis.t;
        const scanner = new browser.Scanner();
        const controller = new camera.CameraScanner(video, scanner, { pauseWhenHidden: false });
        await controller.start();
        setVisibility("hidden");
        const kept = live(log.streams.at(-1));
        setVisibility("visible");
        controller.stop();
        scanner.dispose();
        return kept;
      });
      assert.equal(outcome, true);
    });

    test("a cancelled start whose camera request fails resolves false", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video } = globalThis.t;
        const scanner = new browser.Scanner();
        const saved = navigator.mediaDevices;
        Object.defineProperty(navigator, "mediaDevices", {
          configurable: true,
          value: {
            getUserMedia: () =>
              new Promise((_, reject) =>
                setTimeout(() => reject(new DOMException("No camera", "NotFoundError")), 100),
              ),
          },
        });
        const errors = [];
        const controller = new camera.CameraScanner(video, scanner, {
          onError: (error) => errors.push(error.message),
        });
        const starting = controller.start();
        controller.stop();
        const started = await starting;
        Object.defineProperty(navigator, "mediaDevices", { configurable: true, value: saved });
        scanner.dispose();
        return { started, errors };
      });
      assert.deepEqual(outcome, { started: false, errors: [] });
    });

    test("an error in onScan is reported and scanning continues", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video } = globalThis.t;
        const scanner = new browser.Scanner();
        const reported = [];
        const onReported = (event) => {
          reported.push(event.error.message);
          event.preventDefault();
        };
        window.addEventListener("error", onReported);
        const errors = [];
        let scans = 0;
        let second;
        const scannedTwice = new Promise((resolve) => (second = resolve));
        const controller = new camera.CameraScanner(video, scanner, {
          onScan() {
            if (++scans === 2) second();
            if (scans === 1) throw new Error("app bug");
          },
          onError: (error) => errors.push(error.message),
        });
        await controller.start();
        await scannedTwice;
        const running = controller.running;
        controller.stop();
        scanner.dispose();
        window.removeEventListener("error", onReported);
        return { reported, errors, running };
      });
      assert.deepEqual(outcome, { reported: ["app bug"], errors: [], running: true });
    });

    test("onDetect reports a barcode once, after confirmations consecutive reads", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video, sleep, waitFor } = globalThis.t;
        const scanner = new browser.Scanner({ formats: ["EAN13"] });
        let reads = 0;
        let readsAtDetect = -1;
        const detected = [];
        let detectedOnce;
        const firstDetection = new Promise((resolve) => (detectedOnce = resolve));
        const controller = new camera.CameraScanner(video, scanner, {
          confirmations: 3,
          onScan: (result) => {
            if (result.barcodes.length > 0) reads++;
          },
          onDetect: (barcode) => {
            if (readsAtDetect < 0) readsAtDetect = reads;
            detected.push(barcode.text);
            detectedOnce();
          },
        });
        await controller.start();
        await firstDetection;
        // The barcode stays in view, so it is not reported again: wait for more reads,
        // over at least the time after which a missing barcode may be forgotten.
        await sleep(500);
        await waitFor(() => reads >= readsAtDetect + 10, "more reads");
        controller.stop();
        scanner.dispose();
        return { readsAtDetect, detected, readsAfter: reads };
      });
      const text = await page.evaluate(() => globalThis.t.text);
      assert.equal(outcome.readsAtDetect, 3);
      assert.deepEqual(outcome.detected, [text]);
      assert.ok(outcome.readsAfter >= 13, `reads: ${outcome.readsAfter}`);
    });

    test("scanInterval spaces scans apart", async (context) => {
      if (skip) return context.skip(skip);
      const gaps = await page.evaluate(async () => {
        const { camera, browser, video, waitFor } = globalThis.t;
        const scanner = new browser.Scanner({ formats: ["EAN13"] });
        const starts = [];
        const timed = {
          scan(source, options) {
            starts.push(performance.now());
            return scanner.scan(source, options);
          },
        };
        const controller = new camera.CameraScanner(video, timed, { scanInterval: 250 });
        await controller.start();
        await waitFor(() => starts.length >= 5, "five scans");
        controller.stop();
        scanner.dispose();
        return starts.slice(1).map((time, i) => time - starts[i]);
      });
      assert.ok(gaps.length >= 4, `scans: ${gaps.length + 1}`);
      // Timers may fire a few milliseconds early.
      assert.ok(Math.min(...gaps) >= 245, `gaps: ${gaps.join(", ")}`);
    });

    // Forgetting a barcode depends on the time between scans, so these tests replace
    // performance.now(): every scan takes a set time, however slow the runner is.

    /**
     * Run onDetect with `confirmations: 2`, 100 ms per scan, while scans after the
     * first detection read nothing until at least `hideScans` scans and `hideMs`
     * have passed. Resolves after `detections` detections, or ten reads after the
     * barcode is shown again.
     */
    async function detectAround(hideScans, hideMs, detections) {
      return page.evaluate(
        async ([hideScans, hideMs, detections]) => {
          const { camera, browser, video, waitFor } = globalThis.t;
          const scanner = new browser.Scanner({ formats: ["EAN13"] });
          let clock = 0;
          let scans = 0;
          let hiding = false;
          let misses = 0;
          let hiddenSince = 0;
          let lastHidden = -1;
          let shown = false;
          let readsAfter = 0;
          const flaky = {
            async scan(source, options) {
              scans++;
              const now = clock;
              clock += 100;
              if (hiding) {
                if (misses === 0) hiddenSince = now;
                if (misses < hideScans || now - hiddenSince < hideMs) {
                  misses++;
                  lastHidden = scans;
                  return { barcodes: [], values: [], best: undefined };
                }
                hiding = false;
                shown = true;
              }
              return scanner.scan(source, options);
            },
          };
          const reported = [];
          const onReported = (event) => {
            reported.push(event.error.message);
            event.preventDefault();
          };
          window.addEventListener("error", onReported);
          const detectedAt = [];
          const controller = new camera.CameraScanner(video, flaky, {
            confirmations: 2,
            onScan(result) {
              if (shown && result.barcodes.length > 0) readsAfter++;
            },
            onDetect() {
              detectedAt.push(scans);
              if (detectedAt.length === 1) {
                hiding = true;
                throw new Error("app bug");
              }
            },
          });
          performance.now = () => clock;
          try {
            await controller.start();
            await waitFor(
              () => detectedAt.length >= detections || readsAfter >= 10,
              "the barcode to be read again",
            );
          } finally {
            delete performance.now;
            controller.stop();
            scanner.dispose();
            window.removeEventListener("error", onReported);
          }
          return { detectedAt, lastHidden, misses, reported };
        },
        [hideScans, hideMs, detections],
      );
    }

    test("onDetect ignores a barcode missing from a few scans; its errors are reported", async (context) => {
      if (skip) return context.skip(skip);
      // Three missed scans of 100 ms stay below 500 ms.
      const outcome = await detectAround(3, 0, 2);
      assert.equal(outcome.misses, 3);
      assert.deepEqual(outcome.detectedAt.length, 1);
      assert.deepEqual(outcome.reported, ["app bug"]);
    });

    test("onDetect ignores a barcode missing for 500 ms in fewer than three scans", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video, waitFor } = globalThis.t;
        const scanner = new browser.Scanner({ formats: ["EAN13"] });
        let clock = 0;
        let hide = 0;
        let readsAfter = 0;
        // After the first detection, two scans read nothing and take 400 ms each; the
        // others take 100 ms.
        const slow = {
          async scan(source, options) {
            if (hide > 0) {
              hide--;
              clock += 400;
              return { barcodes: [], values: [], best: undefined };
            }
            clock += 100;
            return scanner.scan(source, options);
          },
        };
        let detections = 0;
        const controller = new camera.CameraScanner(video, slow, {
          onScan(result) {
            if (detections > 0 && hide === 0 && result.barcodes.length > 0) readsAfter++;
          },
          onDetect() {
            if (++detections === 1) hide = 2;
          },
        });
        performance.now = () => clock;
        try {
          await controller.start();
          await waitFor(() => detections > 1 || readsAfter >= 10, "reads after the gap");
        } finally {
          delete performance.now;
          controller.stop();
          scanner.dispose();
        }
        return { detections, hide };
      });
      assert.deepEqual(outcome, { detections: 1, hide: 0 });
    });

    test("onDetect reports again after the barcode was gone for three scans and 500 ms", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await detectAround(3, 600, 2);
      assert.ok(outcome.misses >= 3, `misses: ${outcome.misses}`);
      // Two reads after the gap confirm the barcode again.
      assert.equal(outcome.detectedAt.length, 2);
      assert.equal(outcome.detectedAt[1], outcome.lastHidden + 2);
      assert.deepEqual(outcome.reported, ["app bug"]);
    });

    test("region scans part of the frame and keeps frame coordinates", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video, until } = globalThis.t;
        const scanner = new browser.Scanner({ formats: ["EAN13"] });
        let size;
        /** The first `count` results, or the first with a barcode. */
        async function scanWith(region, count) {
          let onScan;
          const results = [];
          const controller = new camera.CameraScanner(video, scanner, {
            region,
            onScan: (result) => onScan?.(result),
          });
          const done = until(
            (callback) => (onScan = callback),
            (result) => results.push(result) >= count || result.barcodes.length > 0,
          );
          await controller.start();
          await done;
          size = [video.videoWidth, video.videoHeight];
          controller.stop();
          return results.at(-1);
        }
        const whole = await scanWith(undefined, 1000);
        const band = await scanWith({ left: 0, top: 0.25, width: 1, height: 0.5 }, 1000);
        const blank = await scanWith({ left: 0, top: 0, width: 1, height: 0.15 }, 5);
        scanner.dispose();
        return {
          size,
          whole: whole.barcodes[0]?.rect,
          band: band.barcodes[0]?.rect,
          bandPolygon: band.barcodes[0]?.polygon,
          bandBest: band.best?.rect,
          blank: blank.barcodes.length,
        };
      });
      const [, height] = outcome.size;
      assert.ok(outcome.whole && outcome.band, JSON.stringify(outcome));
      // Same bars, so the same columns; the rows stay inside the band.
      assert.ok(Math.abs(outcome.band.left - outcome.whole.left) <= 3, JSON.stringify(outcome));
      // The bars start at row 30; the band starts at row 45, so the shift was applied.
      assert.ok(Math.abs(outcome.band.top - 0.25 * height) <= 4, JSON.stringify(outcome));
      assert.ok(Math.abs(outcome.band.width - outcome.whole.width) <= 3, JSON.stringify(outcome));
      assert.ok(outcome.band.top >= 0.25 * height - 1, JSON.stringify(outcome));
      assert.ok(
        outcome.band.top + outcome.band.height <= 0.75 * height + 1,
        JSON.stringify(outcome),
      );
      for (const [, y] of outcome.bandPolygon) assert.ok(y >= 0.25 * height - 1);
      assert.deepEqual(outcome.bandBest, outcome.band);
      assert.equal(outcome.blank, 0);
    });

    test("a tiny region scans at least 3×3 pixels, cropped once per frame", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video, sleep, waitFor } = globalThis.t;
        const scanner = new browser.Scanner();
        const sizes = [];
        const recording = {
          scan(source, options) {
            sizes.push(`${source.width}x${source.height}`);
            return scanner.scan(source, options);
          },
        };
        const errors = [];
        const original = window.createImageBitmap;
        let crops = 0;
        window.createImageBitmap = (...args) => {
          crops++;
          return original(...args);
        };
        try {
          const controller = new camera.CameraScanner(video, recording, {
            region: { left: 0.999, top: 0.5, width: 0.001, height: 0.001 },
            onError: (error) => errors.push(error.message),
          });
          await controller.start();
          await waitFor(() => sizes.length >= 5, "five scans");
          controller.stop();
          // A crop started before stop() still reaches its scan.
          await waitFor(() => sizes.length >= crops, "the last crop to be scanned");
          await sleep(100);
        } finally {
          window.createImageBitmap = original;
          scanner.dispose();
        }
        return { sizes: [...new Set(sizes)], errors, copies: crops / sizes.length };
      });
      assert.deepEqual(outcome, { sizes: ["3x3"], errors: [], copies: 1 });
    });

    test("invalid scan options are rejected", async (context) => {
      if (skip) return context.skip(skip);
      const errors = await page.evaluate(() => {
        const { camera, video } = globalThis.t;
        const scanner = {
          scan: () => Promise.resolve({ barcodes: [], values: [], best: undefined }),
        };
        return [
          { confirmations: 0 },
          { confirmations: 1.5 },
          { scanInterval: -1 },
          { scanInterval: Infinity },
          { region: { left: 0.5, top: 0, width: 0.6, height: 1 } },
          { region: { left: 0, top: 0, width: 0, height: 1 } },
        ].map((options) => {
          try {
            new camera.CameraScanner(video, scanner, options);
            return "accepted";
          } catch (error) {
            return error.constructor.name;
          }
        });
      });
      assert.deepEqual(errors, Array(6).fill("TypeError"));
    });

    test("constraints sizes replace the default; the camera choice belongs to start", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video, log } = globalThis.t;
        const scanner = new browser.Scanner();
        let rejected;
        try {
          new camera.CameraScanner(video, scanner, { constraints: { facingMode: "user" } });
        } catch (error) {
          rejected = error.message;
        }
        const controller = new camera.CameraScanner(video, scanner, {
          constraints: { width: { ideal: 640 }, frameRate: 15 },
        });
        // Before permission, browsers list cameras with empty ids.
        await controller.start({ deviceId: "" });
        controller.stop();
        scanner.dispose();
        return { rejected, request: log.requests.at(-1).video };
      });
      assert.deepEqual(outcome, {
        rejected: "Pass deviceId and facingMode to start(), not constraints",
        request: { width: { ideal: 640 }, frameRate: 15, facingMode: { ideal: "environment" } },
      });
    });

    test("a start cancelled by another start resolves false", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video, log, setDelay, live } = globalThis.t;
        const scanner = new browser.Scanner();
        const controller = new camera.CameraScanner(video, scanner);
        const before = log.streams.length;
        setDelay(200);
        const first = controller.start();
        const second = controller.start({ deviceId: "x" });
        const started = [await first, await second];
        setDelay(0);
        const liveStreams = log.streams.slice(before).filter(live).length;
        controller.stop();
        scanner.dispose();
        return { started, liveStreams };
      });
      assert.deepEqual(outcome, { started: [false, true], liveStreams: 1 });
    });

    test("a reopen waits for a camera request that is still pending", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video, log, live, setVisibility, sleep, waitFor } = globalThis.t;
        const scanner = new browser.Scanner();
        const saved = navigator.mediaDevices;
        let pending = 0;
        let overlapped = 0;
        // The first request stays open, like a permission prompt, until answered.
        let answer;
        let prompt = new Promise((resolve) => (answer = resolve));
        Object.defineProperty(navigator, "mediaDevices", {
          configurable: true,
          value: {
            async getUserMedia(constraints) {
              if (++pending > 1) overlapped++;
              try {
                const waiting = prompt;
                prompt = undefined;
                await waiting;
                return await saved.getUserMedia(constraints);
              } finally {
                pending--;
              }
            },
          },
        });
        const controller = new camera.CameraScanner(video, scanner);
        const before = log.streams.length;
        const starting = controller.start();
        // Hidden and shown while the permission prompt is open.
        await waitFor(() => pending === 1, "the camera request");
        setVisibility("hidden");
        setVisibility("visible");
        // Time for a second request, which must not be made yet.
        await sleep(100);
        answer();
        const started = await starting;
        await waitFor(() => controller.track?.readyState === "live", "the camera to reopen");
        // Time for a further request, which must not be made.
        await sleep(100);
        const streams = log.streams.slice(before);
        const result = {
          started,
          overlapped,
          requests: streams.length,
          live: streams.filter(live).length,
          track: controller.track?.readyState,
        };
        controller.stop();
        Object.defineProperty(navigator, "mediaDevices", { configurable: true, value: saved });
        scanner.dispose();
        return result;
      });
      assert.deepEqual(outcome, {
        started: false,
        overlapped: 0,
        requests: 2,
        live: 1,
        track: "live",
      });
    });

    test("handlers that call stop() receive nothing more from that frame", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, video, sleep, waitFor } = globalThis.t;
        const barcodes = ["1", "2"].map((text) => ({ format: "QRCode", text }));
        const scanner = {
          scan: () => Promise.resolve({ barcodes, values: ["1", "2"], best: barcodes[0] }),
        };
        const run = async (stopIn) => {
          const calls = [];
          const controller = new camera.CameraScanner(video, scanner, {
            onScan() {
              calls.push("scan");
              if (stopIn === "onScan") controller.stop();
            },
            onDetect(barcode) {
              calls.push(barcode.text);
              if (stopIn === "onDetect") controller.stop();
            },
          });
          await controller.start();
          await waitFor(() => !controller.running, `stop() in ${stopIn}`);
          // Time for calls that must not follow.
          await sleep(300);
          return calls;
        };
        return { onScan: await run("onScan"), onDetect: await run("onDetect") };
      });
      assert.deepEqual(outcome, { onScan: ["scan"], onDetect: ["scan", "1"] });
    });

    test("an error in onError is reported, not left unhandled", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video, sleep, waitFor } = globalThis.t;
        const scanner = new browser.Scanner();
        const reported = [];
        const unhandled = [];
        const onReported = (event) => {
          reported.push(event.error.message);
          event.preventDefault();
        };
        const onUnhandled = (event) => {
          unhandled.push(event.reason?.message);
          event.preventDefault();
        };
        window.addEventListener("error", onReported);
        window.addEventListener("unhandledrejection", onUnhandled);
        const controller = new camera.CameraScanner(video, scanner, {
          onError() {
            throw new Error("app bug");
          },
        });
        await controller.start();
        scanner.dispose();
        await waitFor(() => reported.length > 0, "the reported error");
        // Time for further reports and rejections, which must not follow.
        await sleep(300);
        window.removeEventListener("error", onReported);
        window.removeEventListener("unhandledrejection", onUnhandled);
        return { reported, unhandled, running: controller.running };
      });
      assert.deepEqual(outcome, { reported: ["app bug"], unhandled: [], running: false });
    });

    test("a paused video pauses scanning; a replaced video source stops it", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video, sleep, waitFor } = globalThis.t;
        const scanner = new browser.Scanner();
        let begun = 0;
        let running = 0;
        const counted = {
          async scan(source, options) {
            begun++;
            running++;
            try {
              return await scanner.scan(source, options);
            } finally {
              running--;
            }
          },
        };
        let scans = 0;
        const errors = [];
        const controller = new camera.CameraScanner(video, counted, {
          onScan: () => scans++,
          onError: (error) => errors.push(error.message),
        });
        await controller.start();
        await waitFor(() => scans > 0, "the first scan");
        video.pause();
        const begunAtPause = begun;
        await waitFor(() => running === 0, "the scan in flight");
        // Time for scans, which must not start while paused.
        await sleep(300);
        const paused = { playing: !video.paused, scanning: begun > begunAtPause };
        const before = scans;
        await video.play();
        await waitFor(() => scans > before, "scanning to resume");
        video.srcObject = null;
        await waitFor(() => errors.length > 0, "the error for the replaced source");
        scanner.dispose();
        return { paused, errors, running: controller.running };
      });
      assert.deepEqual(outcome, {
        paused: { playing: false, scanning: false },
        errors: ["The video element's source was replaced"],
        running: false,
      });
    });

    test("without onError, a failure is reported to the global handler", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video, sleep, waitFor } = globalThis.t;
        const scanner = new browser.Scanner();
        const reported = [];
        const onReported = (event) => {
          reported.push(event.error.message);
          event.preventDefault();
        };
        window.addEventListener("error", onReported);
        const controller = new camera.CameraScanner(video, scanner);
        await controller.start();
        scanner.dispose();
        await waitFor(() => reported.length > 0, "the reported error");
        // Time for further reports, which must not follow.
        await sleep(300);
        window.removeEventListener("error", onReported);
        return { reported, running: controller.running };
      });
      assert.deepEqual(outcome, { reported: ["Scanner was disposed"], running: false });
    });

    test("a failed reopen after the page is shown calls onError", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video, setVisibility } = globalThis.t;
        const scanner = new browser.Scanner();
        const errors = [];
        let failed;
        const reported = new Promise((resolve) => (failed = resolve));
        const controller = new camera.CameraScanner(video, scanner, {
          onError: (error) => {
            errors.push(error.name);
            failed();
          },
        });
        await controller.start();
        setVisibility("hidden");
        const saved = navigator.mediaDevices;
        Object.defineProperty(navigator, "mediaDevices", {
          configurable: true,
          value: {
            getUserMedia: () =>
              Promise.reject(new DOMException("Permission revoked", "NotAllowedError")),
          },
        });
        setVisibility("visible");
        await reported;
        Object.defineProperty(navigator, "mediaDevices", { configurable: true, value: saved });
        scanner.dispose();
        return { errors, running: controller.running };
      });
      assert.deepEqual(outcome, { errors: ["NotAllowedError"], running: false });
    });

    test("autofocus is best effort, respects explicit focus and retries on reopening", async (context) => {
      if (skip) return context.skip(skip);
      const result = await page.evaluate(async () => {
        const { camera, video } = globalThis.t;
        const saved = navigator.mediaDevices.getUserMedia;
        const applied = [];
        let rejectFocus = false;
        navigator.mediaDevices.getUserMedia = async (options) => {
          const stream = await saved(options);
          const track = stream.getVideoTracks()[0];
          track.getCapabilities = () => ({ focusMode: ["manual", "continuous"] });
          track.getConstraints = () => ({ width: { ideal: 640 } });
          track.applyConstraints = async (constraints) => {
            applied.push(constraints);
            if (rejectFocus) throw new Error("focus refused");
          };
          return stream;
        };
        const scanner = { scan: async () => ({ values: [], barcodes: [] }) };
        const errors = [];
        const controller = new camera.CameraScanner(video, scanner, {
          onError: (error) => errors.push(error.message),
        });
        try {
          const first = await controller.start();
          const available = controller.continuousFocusAvailable;
          const second = await controller.start();
          rejectFocus = true;
          const fallback = await controller.start();
          controller.stop();
          const stopped = await controller.setContinuousFocus();
          const attempts = applied.length;
          for (const options of [
            { autoFocus: false },
            { constraints: { focusMode: "manual" } },
            { constraints: { advanced: [{ focusMode: "manual" }] } },
          ]) {
            const manual = new camera.CameraScanner(video, scanner, options);
            await manual.start();
            manual.stop();
          }
          return { first, second, fallback, available, stopped, attempts, applied, errors };
        } finally {
          controller.stop();
          navigator.mediaDevices.getUserMedia = saved;
        }
      });
      assert.deepEqual(result, {
        first: true,
        second: true,
        fallback: true,
        available: true,
        stopped: false,
        attempts: 3,
        applied: Array.from({ length: 3 }, () => ({
          width: { ideal: 640 },
          advanced: [{ focusMode: "continuous" }],
        })),
        errors: [],
      });
    });

    test("point focus delegates through the camera lifecycle", async (context) => {
      if (skip) return context.skip(skip);
      const result = await page.evaluate(async () => {
        const { camera, video } = globalThis.t;
        navigator.mediaDevices.getSupportedConstraints = () => ({ pointsOfInterest: true });
        const controller = new camera.CameraScanner(video, {
          scan: async () => ({ values: [], barcodes: [] }),
        });
        await controller.start();
        try {
          const track = controller.track;
          let settings = {};
          track.getCapabilities = () => ({ focusMode: ["continuous"] });
          track.getSettings = () => settings;
          track.applyConstraints = async (next) => {
            settings = Object.assign({}, ...next.advanced);
          };
          const supported = controller.pointFocusAvailable;
          const focused = await controller.focusAt({ x: 0.2, y: 0.8 });
          const points = settings.pointsOfInterest;
          controller.stop();
          return {
            supported,
            focused,
            points,
            stopped: await controller.focusAt({ x: 0.5, y: 0.5 }),
            available: controller.pointFocusAvailable,
          };
        } finally {
          controller.stop();
        }
      });
      assert.deepEqual(result, {
        supported: true,
        focused: true,
        points: [{ x: 0.2, y: 0.8 }],
        stopped: false,
        available: false,
      });
    });

    test("zoom and torch preserve constraints and serialize simultaneous requests", async (context) => {
      if (skip) return context.skip(skip);
      const result = await page.evaluate(async () => {
        const { camera, video } = globalThis.t;
        const controller = new camera.CameraScanner(video, {
          scan: async () => ({ values: [], barcodes: [] }),
        });
        await controller.start();
        try {
          const track = controller.track;
          let constraints = {
            width: { ideal: 640 },
            advanced: [{ focusMode: "continuous", zoom: 1 }],
          };
          let zoom = 1;
          const applied = [];
          track.getCapabilities = () => ({ torch: true, zoom: { min: 1, max: 4, step: 0.1 } });
          track.getConstraints = () => structuredClone(constraints);
          track.getSettings = () => ({ zoom });
          track.applyConstraints = async (next) => {
            await new Promise((resolve) => setTimeout(resolve, 10));
            constraints = next;
            for (const entry of next.advanced) if (entry.zoom !== undefined) zoom = entry.zoom;
            applied.push(next);
          };
          const accepted = await Promise.all([controller.setZoom(2), controller.setTorch(true)]);
          const range = controller.zoomRange;
          range.max = 99;
          const unchangedRange = controller.zoomRange;
          const invalid = [];
          for (const value of [NaN, Infinity, 0, -1, 5]) {
            try {
              await controller.setZoom(value);
            } catch (error) {
              invalid.push(error.name);
            }
          }
          const actual = controller.zoom;
          controller.stop();
          return {
            accepted,
            applied,
            unchangedRange,
            invalid,
            actual,
            stopped: await controller.setZoom(2),
            noRange: controller.zoomRange === undefined,
          };
        } finally {
          controller.stop();
        }
      });
      assert.deepEqual(result, {
        accepted: [true, true],
        applied: [
          { width: { ideal: 640 }, advanced: [{ focusMode: "continuous" }, { zoom: 2 }] },
          {
            width: { ideal: 640 },
            advanced: [{ focusMode: "continuous" }, { zoom: 2 }, { torch: true }],
          },
        ],
        unchangedRange: { min: 1, max: 4, step: 0.1 },
        invalid: Array(5).fill("RangeError"),
        actual: 2,
        stopped: false,
        noRange: true,
      });
    });

    test("unsupported controls and rejected requests leave scanning usable", async (context) => {
      if (skip) return context.skip(skip);
      const result = await page.evaluate(async () => {
        const { camera, video } = globalThis.t;
        const controller = new camera.CameraScanner(video, {
          scan: async () => ({ values: [], barcodes: [] }),
        });
        await controller.start();
        try {
          const track = controller.track;
          track.getCapabilities = undefined;
          const unavailable = [await controller.setZoom(2), await controller.setContinuousFocus()];
          track.getCapabilities = () => ({ zoom: { min: 1, max: 1, step: 0 } });
          const fixed = controller.zoomRange === undefined;
          track.getCapabilities = () => ({ zoom: { min: 1, max: 4, step: 0.1 } });
          track.applyConstraints = async () => {
            throw new Error("zoom refused");
          };
          let rejection;
          try {
            await controller.setZoom(2);
          } catch (error) {
            rejection = error.message;
          }
          track.applyConstraints = async () => {};
          return {
            unavailable,
            fixed,
            rejection,
            recovered: await controller.setZoom(2),
            running: controller.running,
          };
        } finally {
          controller.stop();
        }
      });
      assert.deepEqual(result, {
        unavailable: [false, false],
        fixed: true,
        rejection: "zoom refused",
        recovered: true,
        running: true,
      });
    });

    test("pending controls cannot report success or touch a replacement camera", async (context) => {
      if (skip) return context.skip(skip);
      const result = await page.evaluate(async () => {
        const { camera, video } = globalThis.t;
        const controller = new camera.CameraScanner(video, {
          scan: async () => ({ values: [], barcodes: [] }),
        });
        await controller.start();
        try {
          const track = controller.track;
          let release,
            applied = 0;
          track.getCapabilities = () => ({ zoom: { min: 1, max: 4, step: 0.1 }, torch: true });
          track.applyConstraints = () => {
            applied++;
            return new Promise((resolve) => {
              release = resolve;
            });
          };
          const zoom = controller.setZoom(2);
          const torch = controller.setTorch(true);
          await new Promise((resolve) => setTimeout(resolve, 0));
          const restarted = await controller.start();
          release();
          return {
            results: await Promise.all([zoom, torch]),
            applied,
            restarted,
            replaced: track !== controller.track,
          };
        } finally {
          controller.stop();
        }
      });
      assert.deepEqual(result, {
        results: [false, false],
        applied: 1,
        restarted: true,
        replaced: true,
      });
    });

    test("setTorch applies the torch when the camera has one; cameras() lists video inputs", async (context) => {
      if (skip) return context.skip(skip);
      const outcome = await page.evaluate(async () => {
        const { camera, browser, video } = globalThis.t;
        const scanner = new browser.Scanner();
        const controller = new camera.CameraScanner(video, scanner);
        await controller.start();
        const track = controller.track;
        const applied = [];
        track.getCapabilities = () => ({ torch: true });
        track.applyConstraints = async (constraints) => applied.push(constraints);
        const result = {
          available: controller.torchAvailable,
          torch: await controller.setTorch(true),
          applied,
          cameras: (await camera.CameraScanner.cameras()).map((device) => device.deviceId),
        };
        controller.stop();
        scanner.dispose();
        return result;
      });
      assert.deepEqual(outcome, {
        available: true,
        torch: true,
        applied: [{ advanced: [{ torch: true }] }],
        cameras: ["back"],
      });
    });

    test("start rejects without requestVideoFrameCallback", async (context) => {
      if (skip) return context.skip(skip);
      const message = await page.evaluate(async () => {
        const { camera, browser, video } = globalThis.t;
        const prototype = HTMLVideoElement.prototype;
        const saved = Object.getOwnPropertyDescriptor(prototype, "requestVideoFrameCallback");
        delete prototype.requestVideoFrameCallback;
        const scanner = new browser.Scanner();
        const controller = new camera.CameraScanner(video, scanner);
        const error = await controller.start().catch((cause) => cause.message);
        Object.defineProperty(prototype, "requestVideoFrameCallback", saved);
        scanner.dispose();
        return error;
      });
      assert.match(message, /needs requestVideoFrameCallback/);
    });

    if (name === "Chrome")
      test("the camera example starts, scans and stops", async (context) => {
        if (skip) return context.skip(skip);
        const example = await browser.newPage();
        try {
          await example.goto(`${origin}/examples/camera.html`);
          await example.click("#start");
          // Chrome's fake camera shows no barcode, so scanned frames report [].
          await example.waitForFunction(() => document.querySelector("pre").textContent === "[]");
          await example.click("#stop");
          const state = await example.evaluate(() => ({
            stream: document.querySelector("video").srcObject,
            start: document.querySelector("#start").disabled,
          }));
          assert.deepEqual(state, { stream: null, start: false });
        } finally {
          await example.close();
        }
      });

    if (name === "Chrome")
      test("opens Chrome's fake camera with the default constraints", async (context) => {
        if (skip) return context.skip(skip);
        const outcome = await page.evaluate(async () => {
          const { camera, browser, video } = globalThis.t;
          const saved = navigator.mediaDevices;
          // Removing the page's override exposes the browser's own camera access.
          delete navigator.mediaDevices;
          const scanner = new browser.Scanner();
          let frames = 0;
          let resolveFrames;
          const scanned = new Promise((resolve) => (resolveFrames = resolve));
          const controller = new camera.CameraScanner(video, scanner, {
            onScan: () => ++frames === 3 && resolveFrames(),
          });
          await controller.start();
          await scanned;
          const track = controller.track;
          const settings = track.getSettings();
          const cameras = await camera.CameraScanner.cameras();
          const torch = await controller.setTorch(true);
          controller.stop();
          scanner.dispose();
          Object.defineProperty(navigator, "mediaDevices", { configurable: true, value: saved });
          return {
            size: [settings.width, settings.height],
            ended: track.readyState,
            cameras: cameras.length,
            torch,
          };
        });
        assert.deepEqual(outcome.size, [1280, 720]);
        assert.equal(outcome.ended, "ended");
        assert.ok(outcome.cameras >= 1);
        assert.equal(outcome.torch, false);
      });
  });
}
