// The tapirscan/browser worker, with the WASM file of every format.
import { serve } from "./browser-worker-core.js";

// The literal URL lets bundlers such as Vite and webpack emit the file without configuration.
// It is resolved only when needed: a worker inlined as a blob: URL has no base for it.
serve("medium.wasm", () => new URL("../wasm/medium.wasm", import.meta.url));
