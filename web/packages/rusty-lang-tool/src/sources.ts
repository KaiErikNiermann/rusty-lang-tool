// Where artifacts are downloaded from. A source is a string so that it can be sent to the worker:
// either a base URL the asset name is appended to, or a template with an `{asset}` placeholder.

import { RltError } from "./errors.js";

/** A base URL (`https://host/rlt/`) or a URL template containing `{asset}`. */
// A named alias on purpose: it is exported and documents what the strings mean in the public API.
// eslint-disable-next-line sonarjs/redundant-type-aliases
export type ArtifactSource = string;

const PLACEHOLDER = "{asset}";

/** The URL of `asset` on `source`. */
export function assetUrl(source: ArtifactSource, asset: string): string {
  if (source.includes(PLACEHOLDER)) return source.replaceAll(PLACEHOLDER, () => encodeURIComponent(asset));
  return source.endsWith("/") ? `${source}${encodeURIComponent(asset)}` : `${source}/${encodeURIComponent(asset)}`;
}

/**
 * Check a source list: non-empty, every entry resolvable against `base` (relative URLs are fine in a
 * page). Returns the list with relative entries made absolute, because a worker resolves relative
 * URLs against its own script URL, not the page.
 *
 * @throws {RltError} `invalid-options` on an empty list or an unparseable entry.
 */
export function normalizeSources(sources: readonly ArtifactSource[], base: string | undefined): ArtifactSource[] {
  if (sources.length === 0) throw new RltError("invalid-options", "`sources` needs at least one artifact host");
  return sources.map((s) => absolute(s, base, "sources"));
}

/** `url` made absolute against `base`; a template keeps its placeholder. */
export function absolute(url: string, base: string | undefined, option: string): string {
  try {
    // `{` and `}` survive URL parsing percent-encoded; put the placeholder back afterwards.
    return new URL(url, base).href.replaceAll("%7Basset%7D", () => PLACEHOLDER);
  } catch {
    throw new RltError("invalid-options", `\`${option}\` entry ${JSON.stringify(url)} is not a valid URL`);
  }
}
