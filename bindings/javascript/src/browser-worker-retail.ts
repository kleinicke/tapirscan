// The tapirscan/browser/retail worker, with the WASM file of EAN and UPC alone.
import { serve } from "./browser-worker-core.js";

// The literal URL lets bundlers such as Vite and webpack emit the file without configuration.
// It is resolved only when needed: a worker inlined as a blob: URL has no base for it.
serve("retail.wasm", () => new URL("../wasm/retail.wasm", import.meta.url));
