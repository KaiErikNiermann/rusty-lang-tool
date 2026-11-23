// The artifact manifest `web-artifacts.json`, emitted by `cargo xtask web-manifest`: the root of trust
// for every download. It is validated on arrival, so the rest of the package can rely on its shape.

import * as v from "valibot";

import { RltError } from "./errors.js";

/** Lower-case hex SHA-256. */
const Sha256 = v.pipe(v.string(), v.regex(/^[\da-f]{64}$/, "expected a hex SHA-256"));
const Size = v.pipe(v.number(), v.integer(), v.minValue(0));
// A flat asset file name: it is appended to the source URL, so it must not walk out of it.
const AssetName = v.pipe(v.string(), v.regex(/^[\w.-]+$/, "expected a flat file name"));

// A language code: two or three lower-case letters, optionally a region or script subtag. Written
// as two alternatives rather than an optional group so the pattern has no nested quantifier.
const LanguageCode = v.pipe(v.string(), v.regex(/^(?:[a-z]{2,3}|[a-z]{2,3}-[A-Za-z]{2,4})$/, "expected a language code"));

const VariantSchema = v.object({ asset: AssetName, sha256: Sha256, bytes: Size });

/** A v2 entry: the gzip variant, an optional brotli variant, and the decompressed size. */
const ArtifactV2Schema = v.object({
  gzip: VariantSchema,
  brotli: v.optional(VariantSchema),
  rawBytes: Size,
});

/** A v1 entry: gzip only, with the variant fields inline. */
const ArtifactV1Schema = v.object({ asset: AssetName, sha256: Sha256, bytes: Size, rawBytes: Size });

const ArtifactSchema = v.union([ArtifactV2Schema, ArtifactV1Schema]);

const LanguageSchema = v.object({
  label: v.string(),
  totalBytes: Size,
  files: v.object({
    "tagger.rkyv": ArtifactSchema,
    "grammar.rkyv": ArtifactSchema,
    "disambig.rkyv": v.optional(ArtifactSchema),
    "confusion.rkyv": v.optional(ArtifactSchema),
    "synth.rkyv": v.optional(ArtifactSchema),
  }),
});

const RawManifestSchema = v.object({
  schemaVersion: v.picklist([1, 2]),
  ltVersion: v.string(),
  shared: v.object({ "segment.srx": ArtifactSchema }),
  languages: v.record(LanguageCode, LanguageSchema),
});

/** One compressed encoding of an artifact. */
export interface Variant {
  /** Asset file name on the host (`en-tagger.rkyv.gz`). */
  asset: string;
  /** Hex SHA-256 of the compressed bytes: checked after download, and the cache key. */
  sha256: string;
  /** Compressed size in bytes. */
  bytes: number;
}

/** One artifact in every encoding published, plus its decompressed size. */
export interface Artifact {
  gzip: Variant;
  /** Present when the fast track has a brotli encoding of this artifact. */
  brotli?: Variant;
  rawBytes: number;
}

/** The artifact files a language can ship. */
export type ArtifactFile = "tagger.rkyv" | "grammar.rkyv" | "disambig.rkyv" | "confusion.rkyv" | "synth.rkyv";

/** One language's artifacts. */
export interface LanguageEntry {
  label: string;
  totalBytes: number;
  files: { "tagger.rkyv": Artifact; "grammar.rkyv": Artifact } & Partial<
    Record<"disambig.rkyv" | "confusion.rkyv" | "synth.rkyv", Artifact>
  >;
}

/** The manifest in its current (v2) shape; a v1 manifest is lifted to it on load. */
export interface Manifest {
  schemaVersion: 2;
  ltVersion: string;
  shared: { "segment.srx": Artifact };
  languages: Record<string, LanguageEntry>;
}

type RawArtifact = v.InferOutput<typeof ArtifactSchema>;

function lift(ref: RawArtifact): Artifact {
  if ("gzip" in ref) {
    return ref.brotli
      ? { gzip: ref.gzip, brotli: ref.brotli, rawBytes: ref.rawBytes }
      : { gzip: ref.gzip, rawBytes: ref.rawBytes };
  }
  return { gzip: { asset: ref.asset, sha256: ref.sha256, bytes: ref.bytes }, rawBytes: ref.rawBytes };
}

function liftLanguage(l: v.InferOutput<typeof LanguageSchema>): LanguageEntry {
  const files: LanguageEntry["files"] = {
    "tagger.rkyv": lift(l.files["tagger.rkyv"]),
    "grammar.rkyv": lift(l.files["grammar.rkyv"]),
  };
  for (const key of ["disambig.rkyv", "confusion.rkyv", "synth.rkyv"] as const) {
    const ref = l.files[key];
    if (ref) files[key] = lift(ref);
  }
  return { label: l.label, totalBytes: l.totalBytes, files };
}

/**
 * Validate a parsed manifest of either schema version and return it in the v2 shape.
 *
 * A v1 manifest (gzip only) yields entries without a brotli variant; the fast track then falls back
 * to gzip per artifact.
 *
 * @throws {RltError} `manifest-invalid` when `raw` does not match the schema.
 */
export function parseManifest(raw: unknown): Manifest {
  const parsed = v.safeParse(RawManifestSchema, raw);
  if (!parsed.success) {
    const issue = parsed.issues[0];
    const where = issue ? v.getDotPath(issue) : null;
    const at = where ? ` at ${where}` : "";
    throw new RltError(
      "manifest-invalid",
      `artifact manifest does not match the schema${at}: ${issue?.message ?? "unknown issue"}`,
    );
  }
  const m = parsed.output;
  return {
    schemaVersion: 2,
    ltVersion: m.ltVersion,
    shared: { "segment.srx": lift(m.shared["segment.srx"]) },
    languages: Object.fromEntries(Object.entries(m.languages).map(([code, l]) => [code, liftLanguage(l)])),
  };
}

/** Which layers a language can run once fully loaded. */
export type Layer = "spelling" | "grammar" | "confusion";

/** What the page needs to offer a language: from the manifest, without its file hashes. */
export interface LanguageInfo {
  code: string;
  label: string;
  /** Compressed download size of every file, on the gzip track. */
  totalBytes: number;
  layers: Layer[];
}

/** The languages in `manifest`, lightest first. */
export function languagesOf(manifest: Manifest): LanguageInfo[] {
  return Object.entries(manifest.languages)
    .map(([code, l]) => ({
      code,
      label: l.label,
      totalBytes: l.totalBytes,
      layers: l.files["confusion.rkyv"]
        ? (["spelling", "grammar", "confusion"] as Layer[])
        : (["spelling", "grammar"] as Layer[]),
    }))
    .toSorted((a, b) => a.totalBytes - b.totalBytes);
}
