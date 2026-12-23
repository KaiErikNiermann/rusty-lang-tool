// Public surface of `rusty-lang-tool`. Editor-specific bindings live in subpath entries
// (`rusty-lang-tool/monaco`), so this entry never imports an editor.

export { createChecker } from "./client.js";
export type { Checker, CheckerOptions, CheckOptions, LoadOptions } from "./client.js";
export { ERROR_CODES, RltError } from "./errors.js";
export type { ErrorCode } from "./errors.js";
export { applyEdits, planFixes } from "./fixes.js";
export type { TextEdit } from "./fixes.js";
export { languagesOf, parseManifest } from "./manifest.js";
export type { Artifact, LanguageEntry, LanguageInfo, Layer, Manifest, Variant } from "./manifest.js";
export type { EventSource, Readable } from "./observable.js";
export type { InlineRunner } from "./protocol.js";
export type { ArtifactSource } from "./sources.js";
export { byteRangeToUtf16, byteToUtf16 } from "./spans.js";
export { detectSupport } from "./support.js";
export type { Feature, SupportReport } from "./support.js";
export { TRACKS } from "./types.js";
export type {
  CheckerEvent,
  CheckResult,
  Diagnostic,
  DiagnosticSource,
  LayerEvent,
  Level,
  LoadPlan,
  LoadState,
  Range,
  Suggestion,
  Track,
} from "./types.js";
export type { WasmInput } from "./wasm.js";
