// The demo is client-only: the WASM engine and Monaco are browser-only, so no server render attempts
// to touch them. The route is still prerendered, as a static shell the browser then hydrates.
export const ssr = false;
