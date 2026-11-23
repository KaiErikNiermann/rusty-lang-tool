/** A platform feature the checker cannot run without. */
export type Feature = "WebAssembly" | "WebCrypto" | "DecompressionStream" | "fetch";

export interface SupportReport {
  supported: boolean;
  /** What is missing. `WebCrypto` is missing on pages served over plain `http:` (except localhost). */
  missing: Feature[];
}

/** Whether this environment can run the checker, and if not, what it lacks. */
export function detectSupport(): SupportReport {
  const g = globalThis as Partial<typeof globalThis>;
  const checks: [Feature, boolean][] = [
    ["WebAssembly", typeof g.WebAssembly?.instantiate === "function"],
    ["WebCrypto", typeof g.crypto?.subtle?.digest === "function"],
    ["DecompressionStream", typeof g.DecompressionStream === "function"],
    ["fetch", typeof g.fetch === "function"],
  ];
  const missing = checks.filter(([, ok]) => !ok).map(([f]) => f);
  return { supported: missing.length === 0, missing };
}
