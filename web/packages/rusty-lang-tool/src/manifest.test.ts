import { describe, expect, it } from "vitest";

import { RltError } from "./errors.js";
import { languagesOf, parseManifest } from "./manifest.js";

const sha = (c: string) => c.repeat(64);

const v1 = {
  schemaVersion: 1,
  ltVersion: "v6.7",
  shared: { "segment.srx": { asset: "segment.srx.gz", sha256: sha("a"), bytes: 10, rawBytes: 100 } },
  languages: {
    en: {
      label: "English",
      totalBytes: 30,
      files: {
        "tagger.rkyv": { asset: "en-tagger.rkyv.gz", sha256: sha("b"), bytes: 20, rawBytes: 200 },
        "grammar.rkyv": { asset: "en-grammar.rkyv.gz", sha256: sha("c"), bytes: 30, rawBytes: 300 },
      },
    },
  },
};

function codeOf(f: () => unknown): string | undefined {
  try {
    f();
  } catch (err) {
    return err instanceof RltError ? err.code : "not an RltError";
  }
  return undefined;
}

describe("parseManifest", () => {
  // A deployed v2 reader once got a v1 manifest from an older artifact release and broke on
  // `gzip` being undefined; v1 entries are lifted to the v2 shape.
  it("lifts a schemaVersion 1 manifest to v2 without brotli variants", () => {
    const m = parseManifest(v1);
    expect(m.schemaVersion).toBe(2);
    expect(m.languages.en?.files["tagger.rkyv"]).toEqual({
      gzip: { asset: "en-tagger.rkyv.gz", sha256: sha("b"), bytes: 20 },
      rawBytes: 200,
    });
  });

  it("keeps a v2 brotli variant", () => {
    const srx = {
      gzip: { asset: "segment.srx.gz", sha256: sha("a"), bytes: 10 },
      brotli: { asset: "segment.srx.br", sha256: sha("d"), bytes: 7 },
      rawBytes: 100,
    };
    const m = parseManifest({ ...v1, schemaVersion: 2, shared: { "segment.srx": srx }, languages: {} });
    expect(m.shared["segment.srx"]).toEqual(srx);
  });

  it.each([
    ["a non-object", "nope"],
    ["an unknown schema version", { ...v1, schemaVersion: 3 }],
    ["a short hash", { ...v1, shared: { "segment.srx": { ...v1.shared["segment.srx"], sha256: "ab" } } }],
    ["an asset name with a path", { ...v1, shared: { "segment.srx": { ...v1.shared["segment.srx"], asset: "../x.gz" } } }],
    ["a language without a grammar", { ...v1, languages: { en: { ...v1.languages.en, files: { "tagger.rkyv": v1.languages.en.files["tagger.rkyv"] } } } }],
  ])("rejects %s with manifest-invalid", (_name, raw) => {
    expect(codeOf(() => parseManifest(raw))).toBe("manifest-invalid");
  });
});

describe("languagesOf", () => {
  it("lists languages lightest first with their layers", () => {
    const m = parseManifest(v1);
    expect(languagesOf(m)).toEqual([{ code: "en", label: "English", totalBytes: 30, layers: ["spelling", "grammar"] }]);
  });
});
