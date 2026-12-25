# Scanning with a camera in the browser

`tapirscan/camera` shows a camera in a `<video>` and scans its frames with any
[browser scanner](../bindings/javascript/README.md#browser-apps-react-and-svelte). It is a
preview: its API may change in minor releases. It needs HTTPS or `localhost`.

```js
import { Scanner } from "tapirscan/browser";
import { CameraScanner } from "tapirscan/camera";

const scanner = new Scanner({ formats: ["EAN13", "QRCode"] });
const camera = new CameraScanner(video, scanner, {
  onDetect: (barcode) => console.log(barcode.text), // once per appearance
  onError: (error) => console.error(error), // the scanner failed or the camera ended
});
await camera.start(); // rejects if permission is denied or there is no camera
camera.stop(); // before scanner.dispose(), which would otherwise report through onError
```

[camera.html](../bindings/javascript/examples/camera.html) is a complete page: run
`python3 -m http.server` in `bindings/javascript` or the installed package and open
`/examples/camera.html` on localhost.

[Results](#frames-and-results) · [React](#react) · [Overlay](#drawing-results-over-the-video) · [Region](#scanning-a-region) · [Camera and zoom](#camera-picker-and-zoom) · [Focus and torch](#focus-and-torch) · [Lists of codes](#scan-one-or-build-a-list) · [Speed on phones](#speed-on-phones) · [Angular](#angular-root-service) · [Recorded video](#recorded-video)

## Frames and results

- **`onScan(result)`** receives every scanned frame, also those without a barcode.
- **`onDetect(barcode)`** is called once per appearance. A barcode is gone when it is missing
  from at least 3 scans in a row and for at least 500 ms, so one blurred frame doesn't report it
  twice. Barcodes with the same format and text count as one. `confirmations: 3` waits for three
  scans in a row that read it, which filters out a single misread.
- **One frame is scanned at a time.** Slow devices skip frames instead of queueing them.
  `scanInterval: 200` starts scans at least 200 ms apart. `scanOptions` applies to every frame.
- **Pausing the `<video>`** pauses scanning, for example to freeze the frame of a detection.
  `stop()` also releases the camera; no result arrives after it.
- **A hidden page** releases the camera and opens it again when it is shown.
  `pauseWhenHidden: false` keeps it open.
- **`start()`** resolves to `true` once the camera is open, and to `false` when `stop()` or
  another `start()` cancelled it or the page is hidden.
- **Errors:** a frame that fails is skipped; three failures in a row stop the camera and call
  `onError`. Errors thrown by `onScan` or `onDetect` don't stop scanning. They go to the global
  error handler, as do failures without `onError`.
- **Camera settings:** `constraints` adds video constraints; a `width` or `height` replaces the
  default 1280×720. `camera.track` is the open `MediaStreamTrack`.

The controller sets `muted` and `playsinline` for iOS and needs `requestVideoFrameCallback`
(Firefox 132 or later). It never disposes the scanner.

## React

One scanner serves every mount of the component; only the camera starts and stops with it. In
Next.js, add `"use client";` at the top.

```jsx
import { useEffect, useRef, useState } from "react";
import { Scanner } from "tapirscan/browser";
import { CameraScanner } from "tapirscan/camera";

// One scanner for the page, created on first use; call getScanner() early to preload it.
let scanner;
export const getScanner = () => (scanner ??= new Scanner({ formats: ["EAN13", "QRCode"] }));

export default function BarcodeScanner() {
  const video = useRef(null);
  const [barcodes, setBarcodes] = useState([]);
  const [error, setError] = useState(null);

  useEffect(() => {
    const camera = new CameraScanner(video.current, getScanner(), {
      // Skip re-rendering for consecutive empty frames.
      onScan: ({ barcodes }) =>
        setBarcodes((shown) => (barcodes.length || shown.length ? barcodes : shown)),
      onError: (cause) => setError(cause.message),
    });
    camera.start().catch((cause) => setError(cause.message));
    return () => camera.stop();
  }, []);

  return (
    <>
      <video ref={video} />
      {error && <p role="alert">{error}</p>}
      {barcodes.map((barcode, i) => (
        <p key={i}>
          {barcode.format}: {barcode.text}
        </p>
      ))}
    </>
  );
}
```

## Drawing results over the video

`polygon` is in frame pixels (`videoWidth` × `videoHeight`). A canvas of that size, laid over the
video with the same CSS box, `object-fit` and mirroring `transform`, needs no conversion:

```html
<div style="position: relative">
  <video style="display: block; width: 100%"></video>
  <canvas
    style="position: absolute; inset: 0; width: 100%; height: 100%; pointer-events: none"
  ></canvas>
</div>
```

```js
const overlay = document.querySelector("canvas");
function draw({ barcodes }) {
  overlay.width = video.videoWidth; // also clears the canvas
  overlay.height = video.videoHeight;
  const context = overlay.getContext("2d");
  context.lineWidth = 4;
  context.strokeStyle = "lime";
  for (const { polygon } of barcodes) {
    context.beginPath();
    for (const [x, y] of polygon) context.lineTo(x, y);
    context.closePath();
    context.stroke();
  }
}
// new CameraScanner(video, scanner, { onScan: draw, onError })
```

Over a photo, draw the same way on a canvas of `result.imageSize`, the size of the upright photo.

## Scanning a region

`region` scans only part of each frame and ignores barcodes outside it, such as neighbors on a
shelf. Results keep whole-frame coordinates.

```js
// The middle 60% horizontally and 40% vertically, as a wide viewfinder:
const camera = new CameraScanner(video, scanner, {
  region: { left: 0.2, top: 0.3, width: 0.6, height: 0.4 },
  onDetect,
  onError,
});
```

The values are fractions of the frame's width and height, so a region that is square on a
landscape 1280×720 frame isn't square on a portrait 720×1280 one. For a single image, draw its
region into a canvas, scan the canvas and add the region's `left` and `top` to each result.

## Camera picker and zoom

`start()` prefers the back camera and falls back to any other. `start({ facingMode: "user" })`
prefers the front camera, and `start({ deviceId })` opens exactly that device. Calling it while
the camera runs switches cameras.

```js
await camera.start(); // browsers show labels only after permission
const select = document.querySelector("select");
select.replaceChildren(
  ...(await CameraScanner.cameras()).map(
    (c, i) => new Option(c.label || `Camera ${i + 1}`, c.deviceId),
  ),
);
select.onchange = () => camera.start({ deviceId: select.value });

const zoom = camera.zoomRange; // { min, max, step }, or undefined without adjustable zoom
if (zoom) await camera.setZoom(Math.max(zoom.min, Math.min(2, zoom.max)));
```

Store `select.value` to reopen the same camera next time; `start({ deviceId })` rejects if that
device is gone, so fall back to `start()`. `camera.zoom` is the current value, which the browser
may round. Read `zoomRange` again after switching cameras.

If a code stays blurry up close, hold the phone farther away and zoom in: a lens can't focus
closer than its minimum distance, and a barcode doesn't need to fill the preview.

## Focus and torch

| Call                                       | Effect                                                                                                            |
| ------------------------------------------ | ----------------------------------------------------------------------------------------------------------------- |
| `await camera.setContinuousFocus()`        | Asks for continuous autofocus, as `start()` does unless `autoFocus` is `false` or `constraints` has a `focusMode` |
| `await camera.focusAt({ x: 0.5, y: 0.5 })` | Focuses on a point, in fractions of the full, unmirrored frame from its top left                                  |
| `await camera.setZoom(2)`                  | Sets a zoom within `zoomRange`                                                                                    |
| `await camera.setTorch(true)`              | Turns the torch on; it goes off when the camera reopens                                                           |

`continuousFocusAvailable`, `pointFocusAvailable`, `zoomRange` and `torchAvailable` tell what the
camera offers. The calls resolve to `false` where it is unavailable or the camera changed
meanwhile, and reject if the device refuses. `true` means that the camera reports the setting,
not that the picture is sharp.

Every iPhone and iPad browser uses WebKit, which has no focus controls for web pages: iOS focuses
by itself there, while zoom and torch work. Point focus works in Chrome on Android. After a tap
on the preview, undo its cropping, rotation and mirroring before you pass the point; a region
doesn't change these coordinates. The point can also change the exposure, and it stays until
`setContinuousFocus()`.

If your app owns the video stream, `CameraControls` offers the same controls without the scanning
loop:

```js
import { CameraControls } from "tapirscan/camera";

const controls = new CameraControls(stream.getVideoTracks()[0]); // changes no setting
if (controls.pointFocusAvailable) await controls.focusAt({ x: 0.5, y: 0.5 });
controls.dispose(); // you still own and stop the stream
```

Use one per track and make all focus, zoom and torch changes through it: it keeps the track's
other constraints and sends one request at a time.

## Scan one or build a list

`tapirscan/session` (a preview) keeps the accepted codes: it ignores repeated reads, counts extra
units and can undo. It needs no camera and also works with photos and in Node.

```js
import { ScanSession } from "tapirscan/session";

const session = new ScanSession({ mode: "list" }); // default mode: "single"
const camera = new CameraScanner(video, scanner, {
  onDetect(barcode) {
    if (session.accept(barcode)) render(session.entries);
    if (session.finished) camera.stop();
  },
});
```

- **`"single"`** finishes with the first accepted code, **`"list"`** with `session.finish()`,
  which returns the entries. A finished session accepts and undoes nothing.
- **`accept(barcode)`** adds a pair of format and text once and returns whether the list changed.
  `accept(entry, { repeat: true })` adds another unit; call it from a button, not for every frame.
- **`entries`** is an unchangeable list of `{ format, text, quantity }` in the order of
  acceptance.
- **`undo()`** takes back the last unit; `canUndo` tells whether there is one.
- **`reset()`** starts an empty session. Keep the session when the camera only reopens.

Your app decides what to accept: if several codes are visible in a single scan, let the user
choose one. It also stops the camera and saves the result.
[scan-session.html](../bindings/javascript/examples/scan-session.html) shows all of this with a
camera, a photo fallback and a list to edit.

## Speed on phones

The times were measured in desktop Chrome and WebKit, the engine of iOS Safari; phones are slower.

- **Create one scanner early and keep it**, at the latest when the scanning view opens and
  without waiting for `ready`. It is ready after 20–50 ms plus the download of 1.3 MB, before a
  phone camera delivers its first frame (0.5–1 s). A new scanner compiles again, and its first
  scans take two to three times as long. Closing a scanning dialog stops the camera, not the
  scanner.
- **Select only the formats you accept.** On 720×1280 frames, Medium takes 17 ms with the retail
  formats and 44 ms with nine 1D formats, QR Code, Data Matrix, Aztec and PDF417; Low takes 5 and
  31 ms. Fine textures such as wood grain or fabric can multiply that. If 2D codes are rare, scan
  them on every other frame with the `formats` option of `scan`. For products alone, use
  [`tapirscan/browser/retail`](BROWSER_DEPLOYMENT.md#what-a-build-contains).
- **Keep Medium.** Low is 1.3–5 times as fast per frame but reads far fewer blurred and small
  codes: in two phone videos of an EAN-13, Medium read 27 of 144 frames and Low 6, so Medium had
  its first read after about 0.2 s and Low after about 1 s.
- **In your own loop, pass the `<video>`, not a canvas copy,** and scan the next frame when a scan
  finishes, as [below](#recorded-video). A fixed wait after each scan adds to every attempt: on
  phone video, `CameraScanner` read the code after 0.24–0.27 s, a loop with 120 ms of waiting after
  0.62–0.65 s. Frames above 1080p cost more to scan.
- **After a scan error, scan the next frame.** A frame that the browser can't read rejects with
  its `DOMException` (check `video.readyState >= 2` first). A failure of the engine or worker
  rejects with a `ScannerError`, and the next scan starts a fresh one. Only a scanner that never
  loaded, because `ready` rejects, or that was disposed fails for good.
- **Memory** grows to the largest image and is freed by `dispose()`. On portrait 720p frames, a
  scanner holds 7–15 MiB in Low, 13–17 in Medium and 16–25 in High; a 12-megapixel photo takes
  41–62 MiB with the retail formats and about 130 MiB with 2D formats. Scan rare large photos with
  a scanner of their own.

To compare scanners in your app, follow the
[phone measurement checklist](COMPARING_SCANNERS.md#measuring-an-integration-on-a-phone).

## Angular root service

```ts
// scanner.service.ts
import { Injectable } from "@angular/core";
import { Scanner } from "tapirscan/browser";

@Injectable({ providedIn: "root" })
export class ScannerService {
  // Created when first injected, shared by every scanning dialog, never disposed.
  readonly scanner = new Scanner({
    formats: ["EAN13", "QRCode"],
    wasmBaseUrl: new URL("tapirscan/", document.baseURI),
    worker: () => new Worker(new URL("./scanner.worker", import.meta.url), { type: "module" }),
  });
}
```

Inject it where the app starts, such as the root component, to load it before the first dialog
opens. Production builds need the `worker` and `wasmBaseUrl` options; see
[Angular](BROWSER_DEPLOYMENT.md#angular). With server-side rendering, inject the service only in
the browser, for example in `afterNextRender`, because `document` is missing on the server.

## Recorded video

Scan a video file with your own loop. Asking for the next frame only after a scan skips the
frames in between, as `CameraScanner` does:

```js
const video = document.querySelector("video"); // <video src="clip.mp4" muted playsinline>
video.requestVideoFrameCallback(async function onFrame() {
  const { barcodes } = await scanner.scan(video);
  for (const barcode of barcodes) console.log(video.currentTime, barcode.text);
  if (!video.ended) video.requestVideoFrameCallback(onFrame);
});
await video.play();
```
