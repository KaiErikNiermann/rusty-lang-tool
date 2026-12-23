import { resolve } from "$app/paths";

import type { Level, Track } from "rusty-lang-tool";

// The site root under the base path (`/<repo>/` on Pages, `/` locally). Not `asset(...)`: that is typed
// against the files in static/, and the manifest + artifacts are only staged there at build time.
const ROOT = resolve("/");

/** The integrity manifest baked into the deployed site (root of trust). */
export const MANIFEST_URL = `${ROOT}web-artifacts.json`;

export const DEFAULT_TRACK: Track = "reliable";

/** `localStorage` key persisting the user's track choice across visits. */
export const TRACK_STORAGE_KEY = "rlt-download-track";

export const DEFAULT_LEVEL: Level = "default";

/** `localStorage` key persisting the user's level choice across visits. */
export const LEVEL_STORAGE_KEY = "rlt-level";

/**
 * Where the compressed artifacts live: the site's own `/artifacts` directory, where the Pages build
 * copies the release assets (GitHub Release downloads send no CORS header, so the page cannot fetch
 * them directly). `VITE_ARTIFACT_BASE_URL` points the demo at another host.
 */
export const ARTIFACT_BASE_URL = import.meta.env.VITE_ARTIFACT_BASE_URL ?? `${ROOT}artifacts`;

/** The language selected on first load (lightest meaningful default). */
export const DEFAULT_LANG = "en";

// A short sample per language, chosen so the deployed L1+L2 path (no L3 confusion / L4 neural, which
// aren't in the released artifacts) flags at least one issue immediately — mostly clear misspellings,
// the most reliable cross-language signal.
export const SAMPLE_TEXT: Record<string, string> = {
  en: "Your going to recieve to many msgs. I should of checked there email yesterday.",
  de: "Ich habe ein Apfel gegessen. Das ist nicht richtig geshrieben.",
  fr: "Je voudrais un caffé et du suchre pour le petit déjeuner.",
  es: "Ayer comí una mazana muy delisiosa en el desayuno.",
  it: "Oggi ho mangato una pizza buonissma con gli amici.",
  ru: "Сегодня я купил хлеп и малако в магазине.",
  ar: "ذهبت إلى المدرسه أمس. هذا ليس صحيحا.",
};
