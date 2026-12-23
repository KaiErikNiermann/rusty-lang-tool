import type { Level } from "./types.js";

/**
 * Every way the checker can fail, as a closed set.
 *
 * The web library page of the docs site (`/docs/using/web-library`) says when each one happens.
 * `retryable` is fixed per code, so a caller can decide on a retry button from the code alone.
 */
export const ERROR_CODES = {
  unsupported: false,
  "wasm-load-failed": true,
  "worker-failed": true,
  "invalid-options": false,
  "manifest-unavailable": true,
  "manifest-invalid": false,
  "unknown-language": false,
  "artifact-unavailable": true,
  "artifact-invalid": false,
  "not-loaded": false,
  "input-too-large": false,
  "check-failed": false,
  aborted: false,
  disposed: false,
} as const satisfies Record<string, boolean>;

export type ErrorCode = keyof typeof ERROR_CODES;

/** The structured-cloneable form of an {@link RltError}, as it crosses the worker boundary. */
export interface SerializedError {
  code: ErrorCode;
  message: string;
}

/** The one error type the package throws. */
export class RltError extends Error {
  override readonly name = "RltError";
  readonly code: ErrorCode;
  readonly retryable: boolean;

  constructor(code: ErrorCode, message: string, options?: { cause?: unknown }) {
    super(message, options);
    this.code = code;
    this.retryable = ERROR_CODES[code];
  }

  toJSON(): SerializedError {
    return { code: this.code, message: this.message };
  }

  static fromJSON(e: SerializedError): RltError {
    return new RltError(e.code, e.message);
  }
}

/** True for an `AbortError` from `fetch`/`AbortSignal`, or an {@link RltError} with code `aborted`. */
export function isAbort(err: unknown): boolean {
  return (
    (err instanceof RltError && err.code === "aborted") ||
    (err instanceof DOMException && err.name === "AbortError")
  );
}

/** The message of any thrown value. */
export function messageOf(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

/**
 * Wrap an unknown failure as an {@link RltError}: an `RltError` passes through, an abort becomes
 * `aborted`, anything else becomes `code`.
 */
export function toRltError(err: unknown, code: ErrorCode): RltError {
  if (err instanceof RltError) return err;
  if (isAbort(err)) return new RltError("aborted", "the operation was aborted", { cause: err });
  return new RltError(code, messageOf(err), { cause: err });
}

/** Throw `aborted` if `signal` has fired. */
export function throwIfAborted(signal: AbortSignal | undefined): void {
  if (signal?.aborted) throw new RltError("aborted", "the operation was aborted");
}

/**
 * The level `check()` was asked for, or the default.
 *
 * @throws {RltError} `invalid-options` for anything that is not a level.
 */
export function levelOf(level: unknown): Level {
  if (level === undefined || level === "default") return "default";
  if (level === "picky") return level;
  throw new RltError("invalid-options", `\`level\` must be "default" or "picky", got ${JSON.stringify(level) ?? typeof level}`);
}

/**
 * Reject what `check()` cannot take: a non-string, or a text over the configured limit.
 *
 * @throws {RltError} `check-failed` or `input-too-large`.
 */
export function assertCheckable(text: unknown, maxTextLength: number): asserts text is string {
  if (typeof text !== "string") throw new RltError("check-failed", "check() needs a string");
  if (text.length > maxTextLength) {
    throw new RltError("input-too-large", `text is ${text.length} UTF-16 code units long; the limit is ${maxTextLength}`);
  }
}
