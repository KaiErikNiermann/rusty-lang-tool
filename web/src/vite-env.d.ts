/// <reference types="vite/client" />

interface ImportMetaEnv {
  /** Base URL of the compressed artifact host (the GitHub Release download dir in production). */
  readonly VITE_ARTIFACT_BASE_URL?: string;
}

interface ImportMeta {
  readonly env: ImportMetaEnv;
}

// Build-time modules from `source-refs.ts` (the docs' commit and resolved source references).
declare module "virtual:docs-version" {
  import type { DocsVersion } from "$lib/site/source.ts";
  const version: DocsVersion;
  export default version;
}

declare module "virtual:source-refs" {
  import type { ResolvedRef } from "$lib/site/source.ts";
  const refs: Readonly<Record<string, ResolvedRef>>;
  export default refs;
}
