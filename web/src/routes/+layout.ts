// Fully static: every route is prerendered to real HTML, and the build crawls internal links, so a
// broken link or #fragment fails the build. Only the demo route turns server rendering off.
export const prerender = true;
