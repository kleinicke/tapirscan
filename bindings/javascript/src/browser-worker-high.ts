// The tapirscan/browser/high worker: only high mode's WASM, so bundlers emit only that file.
import { serve } from "./browser-worker-core.js";

serve({ high: new URL("../wasm/medium.wasm", import.meta.url) });
