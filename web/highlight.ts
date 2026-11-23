/**
 * Code highlighting for the Markdown pages, run at build time through mdsvex. Shiki writes both
 * themes' colours as variables; the stylesheet picks one with `light-dark()`.
 */

import { Check, Copy, X } from "lucide-static";
import { createHighlighter, type Highlighter } from "shiki";

const THEMES = { light: "github-light", dark: "github-dark" } as const;

const LANGUAGES = [
  "typescript",
  "javascript",
  "html",
  "css",
  "svelte",
  "bash",
  "json",
  "rust",
  "toml",
  "yaml",
] as const;

type Language = (typeof LANGUAGES)[number] | "text";

const ALIASES: Readonly<Partial<Record<string, Language>>> = {
  ts: "typescript",
  js: "javascript",
  sh: "bash",
  shell: "bash",
  rs: "rust",
  yml: "yaml",
};

const isLanguage = (name: string): name is Language =>
  name === "text" || (LANGUAGES as readonly string[]).includes(name);

/** The shiki language for a fence's info string, `text` when unknown. */
export function languageOf(name: string | null | undefined): Language {
  const key = name?.toLowerCase() ?? "";
  const resolved = ALIASES[key] ?? key;
  return isLanguage(resolved) ? resolved : "text";
}

/** One highlighter for the whole build, created on first use. */
const shared = (() => {
  let highlighter: Promise<Highlighter> | undefined;
  return () =>
    (highlighter ??= createHighlighter({ themes: Object.values(THEMES), langs: [...LANGUAGES] }));
})();

/** One glyph per state of the copy button; CSS shows the current one. */
const glyph = (svg: string, state: string) =>
  svg.replace("<svg", () => `<svg data-glyph="${state}" aria-hidden="true"`);

const COPY_BUTTON = `<button type="button" class="code-copy" aria-label="Copy code" title="Copy code">${glyph(Copy, "idle")}${glyph(Check, "done")}${glyph(X, "failed")}</button>`;

/** `code` as highlighted HTML in a block with a copy button (CodeCopy.svelte handles its clicks). */
export async function highlight(code: string, lang: string | null | undefined): Promise<string> {
  const highlighter = await shared();
  const html = highlighter.codeToHtml(code.trimEnd(), {
    lang: languageOf(lang),
    themes: THEMES,
    defaultColor: false,
  });
  return `<div class="code-block">${html}${COPY_BUTTON}</div>`;
}
