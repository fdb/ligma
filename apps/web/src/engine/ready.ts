import init from "./pkg/ligma_core";

// init() must run exactly once per page: wasm-bindgen's loader has no
// in-flight guard, so two concurrent calls (e.g. StrictMode's double
// effect) instantiate two WASM instances and the second silently
// rebinds the module's memory — corrupting every live Engine pointer.
let ready: Promise<unknown> | undefined;

/** Loads the engine's code, once. */
export const engineReady = () => (ready ??= init());
