// Public surface of `rusty-lang-tool`. Editor-specific bindings live in subpath entries
// (`rusty-lang-tool/monaco`), so this entry never imports an editor.

export { createChecker } from "./client";
export type { Checker, CheckerOptions, CheckOptions, LoadOptions } from "./client";
export { ERROR_CODES, RltError } from "./errors";
export type { ErrorCode } from "./errors";
export { applyEdits, planFixes } from "./fixes";
export type { TextEdit } from "./fixes";
export { languagesOf, parseManifest } from "./manifest";
export type { Artifact, LanguageEntry, LanguageInfo, Layer, Manifest, Variant } from "./manifest";
export type { EventSource, Readable } from "./observable";
export type { ArtifactSource } from "./sources";
export { byteRangeToUtf16, byteToUtf16 } from "./spans";
export { detectSupport } from "./support";
export type { Feature, SupportReport } from "./support";
export { TRACKS } from "./types";
export type {
  CheckerEvent,
  CheckResult,
  Diagnostic,
  DiagnosticSource,
  LayerEvent,
  LoadPlan,
  LoadState,
  Range,
  Suggestion,
  Track,
} from "./types";
export type { WasmInput } from "./wasm";
