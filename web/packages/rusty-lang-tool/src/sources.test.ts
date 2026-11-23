import { describe, expect, it } from "vitest";

import { assetUrl, normalizeSources } from "./sources.js";

describe("assetUrl", () => {
  it("appends to a base URL with or without a trailing slash", () => {
    expect(assetUrl("https://h/a/", "en-tagger.rkyv.gz")).toBe("https://h/a/en-tagger.rkyv.gz");
    expect(assetUrl("https://h/a", "x.gz")).toBe("https://h/a/x.gz");
  });

  it("fills an {asset} template", () => {
    expect(assetUrl("https://h/get?f={asset}&v=1", "x.gz")).toBe("https://h/get?f=x.gz&v=1");
  });
});

describe("normalizeSources", () => {
  it("makes relative sources absolute and keeps template placeholders", () => {
    expect(normalizeSources(["/artifacts", "mirror/{asset}"], "https://site/app/")).toEqual([
      "https://site/artifacts",
      "https://site/app/mirror/{asset}",
    ]);
  });

  it("rejects an empty list", () => {
    expect(() => normalizeSources([], undefined)).toThrow(/at least one/);
  });
});
