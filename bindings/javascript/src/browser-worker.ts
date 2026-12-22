// The tapirscan/browser worker: every mode.
import { serve } from "./browser-worker-core.js";

// Literal URLs let bundlers such as Vite and webpack emit these assets without
// configuration. Keep the file names in sync with index.ts (verify-package checks).
serve({
  low: new URL("../wasm/low.wasm", import.meta.url),
  medium: new URL("../wasm/medium.wasm", import.meta.url),
  high: new URL("../wasm/high.wasm", import.meta.url),
  "very-high": new URL("../wasm/very-high.wasm", import.meta.url),
});
