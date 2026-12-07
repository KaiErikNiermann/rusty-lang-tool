/**
 * Which measured runs the docs report as current: `metrics/docs.json`, written by
 * `cargo xtask docs-metrics` (`just docs-metrics`). Moving the docs to a new run changes that file
 * and no page.
 */
import * as v from "valibot";

const Pin = v.object({
  /** A directory in `bench/results/`. */
  bench: v.string(),
  /** A directory in `metrics/coverage/`. */
  coverage: v.string(),
});

const files = import.meta.glob<unknown>("../../../../metrics/docs.json", { eager: true, import: "default" });
const raw = Object.values(files)[0];
if (raw === undefined) {
  throw new Error("metrics/docs.json is missing: run `just docs-metrics --bench latest --coverage latest`");
}

export const pin: v.InferOutput<typeof Pin> = v.parse(Pin, raw);
