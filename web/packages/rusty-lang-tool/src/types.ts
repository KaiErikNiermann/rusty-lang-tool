import type { ErrorCode } from "./errors.js";
import type { Layer } from "./manifest.js";

/** Half-open `[start, end)` range. */
export interface Range {
  start: number;
  end: number;
}

/** One proposed replacement for a diagnostic's range. */
export interface Suggestion {
  replacement: string;
}

/** Which layer produced a diagnostic. */
export type DiagnosticSource = "Spelling" | "Grammar" | "Statistical" | "Neural";

/** One issue in the checked text. */
export interface Diagnostic {
  /** UTF-16 code units into the checked text: `text.slice(range.start, range.end)` is the flagged text. */
  range: Range;
  /** UTF-8 byte offsets into the checked text, as the engine reports them. */
  byteRange: Range;
  /** LanguageTool rule id (`A_INFINITIVE`), or `SPELL`. */
  code: string;
  message: string;
  source: DiagnosticSource;
  /** Best first; empty when the rule reports a problem without offering a fix. */
  suggestions: Suggestion[];
}

/**
 * How strict a check is, as LanguageTool's levels: `"picky"` adds the rules it tags picky (mostly
 * typography and style), which it leaves out by default.
 */
export type Level = "default" | "picky";

/** The diagnostics for one text. Ranges are valid for `text` only. */
export interface CheckResult {
  text: string;
  language: string;
  diagnostics: Diagnostic[];
}

/** A layer becoming usable during a load; `"all"` is the single notice of a non-staged load. */
export type LayerEvent = Layer | "all";

/** Progress of the current language load. */
export type LoadState =
  | { kind: "idle" }
  | { kind: "downloading"; language: string; label: string; loaded: number; total: number; pct: number }
  | { kind: "building"; language: string; label: string }
  | { kind: "ready"; language: string; label: string }
  | { kind: "error"; language: string; code: ErrorCode; message: string; retryable: boolean };

/** Things worth knowing that do not fail an operation. */
export type CheckerEvent =
  | { type: "layer"; language: string; layer: LayerEvent }
  | { type: "source-failed"; asset: string; source: string; message: string }
  | { type: "cache-unavailable"; message: string };

/** How a language is downloaded and built. */
export interface LoadPlan {
  codec: "gzip" | "brotli";
  /** Build each layer as soon as its files are in, instead of once every file is in. */
  staged: boolean;
}

/** The two named plans. */
export type Track = "reliable" | "fast";

export const TRACKS: Record<Track, LoadPlan> = {
  /** gzip, inflated by the platform, built once every file is in. */
  reliable: { codec: "gzip", staged: false },
  /** brotli (about a third smaller), inflated in wasm, each layer built as it arrives. */
  fast: { codec: "brotli", staged: true },
};
