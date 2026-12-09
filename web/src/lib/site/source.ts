/**
 * Links from the docs to source code, pinned to the commit the site was built from. The build
 * (`web/source-refs.ts`) resolves each reference's line range; this module only builds the links, so
 * the browser bundle carries no build tooling.
 */

export const GITHUB_REPO = "KaiErikNiermann/rusty-lang-tool";
const LT_REPO = "languagetool-org/languagetool";

export interface DocsVersion {
  readonly repo: string;
  readonly commit: string;
  /** Committer date, `YYYY-MM-DD`. */
  readonly date: string;
  /** The working tree differed from the commit (a local build only). */
  readonly dirty: boolean;
  /** The LanguageTool release the converter tracks (`LT_VERSION` in xtask). */
  readonly ltVersion: string;
  /** The `artifacts-*` release the demo serves; null in a local build. */
  readonly artifactTag: string | null;
}

/** A reference as written in a page. */
export interface SourceRefSpec {
  readonly path: string;
  /** A Rust item: `name`, or `Container::name` (an impl's type, a trait, a module or an enum). */
  readonly item?: string | undefined;
  /** A literal piece of text that occurs on exactly one line of the file. */
  readonly find?: string | undefined;
}

export interface ResolvedRef {
  /** `tree` for a directory, `blob` for a file. */
  readonly kind: "blob" | "tree";
  readonly start?: number;
  readonly end?: number;
}

export function refKey(spec: SourceRefSpec): string {
  return JSON.stringify([spec.path, spec.item ?? "", spec.find ?? ""]);
}

function lineFragment(start?: number, end?: number): string {
  if (start === undefined) return "";
  return end === undefined || end === start ? `#L${String(start)}` : `#L${String(start)}-L${String(end)}`;
}

/** A GitHub permalink: the file or directory at `version.commit`, with the resolved lines. */
export function sourceHref(version: DocsVersion, path: string, ref: ResolvedRef): string {
  return `https://github.com/${version.repo}/${ref.kind}/${version.commit}/${path}${lineFragment(ref.start, ref.end)}`;
}

/** `path:12` or `path:12-40`; the plain path without lines. */
export function sourceLabel(path: string, ref: ResolvedRef): string {
  if (ref.start === undefined) return path;
  return ref.end === undefined || ref.end === ref.start
    ? `${path}:${String(ref.start)}`
    : `${path}:${String(ref.start)}-${String(ref.end)}`;
}

/**
 * A link into LanguageTool's source at a release tag. Tags do not move, so lines written by hand stay
 * right for that release; the tag is part of the reference, not taken from the current pin.
 */
export function ltHref(tag: string, path: string, start?: number, end?: number): string {
  return `https://github.com/${LT_REPO}/blob/${tag}/${path}${lineFragment(start, end)}`;
}

export function commitHref(version: DocsVersion): string {
  return `https://github.com/${version.repo}/tree/${version.commit}`;
}
