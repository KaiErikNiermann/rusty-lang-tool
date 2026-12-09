import { describe, expect, it } from "vitest";

import { commitHref, ltHref, refKey, sourceHref, sourceLabel, type DocsVersion } from "./source.ts";

const VERSION: DocsVersion = {
  repo: "owner/repo",
  commit: "0123456789abcdef0123456789abcdef01234567",
  date: "2026-12-09",
  dirty: false,
  ltVersion: "v6.8",
  artifactTag: null,
};

describe("sourceHref", () => {
  it("pins a file range to the commit", () => {
    expect(sourceHref(VERSION, "crates/a/src/lib.rs", { kind: "blob", start: 10, end: 20 })).toBe(
      "https://github.com/owner/repo/blob/0123456789abcdef0123456789abcdef01234567/crates/a/src/lib.rs#L10-L20",
    );
  });

  it("links one line without a range, and a whole file or directory without a fragment", () => {
    expect(sourceHref(VERSION, "x.rs", { kind: "blob", start: 7, end: 7 })).toMatch(/\/x\.rs#L7$/);
    expect(sourceHref(VERSION, "x.rs", { kind: "blob" })).toMatch(/\/blob\/[0-9a-f]{40}\/x\.rs$/);
    expect(sourceHref(VERSION, "crates/a", { kind: "tree" })).toMatch(/\/tree\/[0-9a-f]{40}\/crates\/a$/);
  });
});

describe("sourceLabel", () => {
  it("shows the lines it links", () => {
    expect(sourceLabel("a.rs", { kind: "blob", start: 3, end: 9 })).toBe("a.rs:3-9");
    expect(sourceLabel("a.rs", { kind: "blob", start: 3, end: 3 })).toBe("a.rs:3");
    expect(sourceLabel("crates/a", { kind: "tree" })).toBe("crates/a");
  });
});

describe("refKey", () => {
  it("tells a missing attribute from an empty one only by the attributes given", () => {
    expect(refKey({ path: "a.rs", item: "f" })).toBe(refKey({ path: "a.rs", item: "f", find: undefined }));
    expect(refKey({ path: "a.rs", item: "f" })).not.toBe(refKey({ path: "a.rs", find: "f" }));
  });
});

describe("ltHref and commitHref", () => {
  it("point at the LanguageTool tag and at the commit's tree", () => {
    expect(ltHref("v6.8", "core/X.java", 5, 8)).toBe(
      "https://github.com/languagetool-org/languagetool/blob/v6.8/core/X.java#L5-L8",
    );
    expect(commitHref(VERSION)).toBe(`https://github.com/owner/repo/tree/${VERSION.commit}`);
  });
});
