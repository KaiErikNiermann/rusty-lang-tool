/**
 * Every page of the site, in reading order. The sidebar, the page titles, the previous/next links and
 * the search palette all read this list. A `stub` page is unfinished: the docs layout puts an
 * under-construction notice under its title.
 */

export interface NavPage {
  readonly title: string;
  /** Route without the base path, as `resolve()` takes it. */
  readonly path: string;
  /** One line for the palette and the overview cards. */
  readonly summary: string;
  /** The page is unfinished (an outline or a draft); absent for a finished page. */
  readonly stub?: true;
}

export interface NavSection {
  readonly title: string;
  readonly pages: readonly NavPage[];
}

export const NAV: readonly NavSection[] = [
  {
    title: "Start",
    pages: [
      {
        title: "Introduction",
        path: "/",
        summary: "What rusty-lang-tool is and where to start",
      },
    ],
  },
  {
    title: "Using it",
    pages: [
      {
        title: "Web demo",
        path: "/demo",
        summary: "Check text in the browser, with nothing sent anywhere",
      },
      {
        title: "Web library",
        path: "/docs/using/web-library",
        summary: "The npm package that hides the wasm handling",
        stub: true,
      },
      {
        title: "Native Rust API",
        path: "/docs/using/native-api",
        summary: "A Rust API for native programs",
        stub: true,
      },
      {
        title: "Server and protocol",
        path: "/docs/using/server",
        summary: "A network entry point for other languages and LanguageTool clients",
        stub: true,
      },
      {
        title: "C FFI",
        path: "/docs/using/ffi",
        summary: "A C interface to the engine",
        stub: true,
      },
      {
        title: "Installing",
        path: "/docs/using/installing",
        summary: "Getting the packages from npm and crates.io",
        stub: true,
      },
    ],
  },
  {
    title: "How it works",
    pages: [
      {
        title: "Overview",
        path: "/docs/how-it-works/overview",
        summary: "The four layers, L1 to L4, and what each one does",
        stub: true,
      },
      {
        title: "Rules and the IR",
        path: "/docs/how-it-works/rules-and-ir",
        summary: "Converting LanguageTool rules to the intermediate representation",
        stub: true,
      },
      {
        title: "The matcher",
        path: "/docs/how-it-works/matcher",
        summary: "How the IR matcher runs a rule over a sentence",
        stub: true,
      },
      {
        title: "The native engine",
        path: "/docs/how-it-works/native-engine",
        summary: "Tokenizer, tagger, disambiguation and synthesis",
        stub: true,
      },
      {
        title: "Artifacts",
        path: "/docs/how-it-works/artifacts",
        summary: "The per-language files the engine loads, and their formats",
        stub: true,
      },
    ],
  },
  {
    title: "Fidelity",
    pages: [
      {
        title: "Oracle and coverage",
        path: "/docs/fidelity/coverage",
        summary: "Measuring agreement with LanguageTool, example by example",
        stub: true,
      },
      {
        title: "Known gaps",
        path: "/docs/fidelity/known-gaps",
        summary: "Where the output still differs from LanguageTool",
        stub: true,
      },
      {
        title: "Upstream adaptability",
        path: "/docs/fidelity/adaptability",
        summary: "How well the converter absorbs past and future LanguageTool releases",
      },
      {
        title: "Benchmarks",
        path: "/docs/fidelity/benchmarks",
        summary: "Speed and memory against LanguageTool on the same texts",
      },
    ],
  },
  {
    title: "Contributing",
    pages: [
      {
        title: "Setup and the Justfile",
        path: "/docs/contributing/setup",
        summary: "Building the project and the recipes for common tasks",
        stub: true,
      },
      {
        title: "Gates and rules",
        path: "/docs/contributing/gates",
        summary: "The checks every change passes, including the semgrep rules",
        stub: true,
      },
      {
        title: "Adding a language",
        path: "/docs/contributing/adding-a-language",
        summary: "What wiring a new language into the build involves",
        stub: true,
      },
    ],
  },
  {
    title: "Reference",
    pages: [
      {
        title: "API reference",
        path: "/docs/reference/api",
        summary: "Generated reference for the public and internal APIs",
        stub: true,
      },
    ],
  },
  {
    title: "Security",
    pages: [
      {
        title: "Security and distribution",
        path: "/docs/security-and-distribution",
        summary: "Integrity checks, supply-chain precautions and licensing",
        stub: true,
      },
    ],
  },
];

export const PAGES: readonly (NavPage & { readonly section: string })[] = NAV.flatMap((section) =>
  section.pages.map((page) => ({ ...page, section: section.title })),
);

/** The page at `path`, ignoring a trailing slash. */
export function pageAt(path: string) {
  const bare = path.length > 1 ? path.replace(/\/$/, "") : path;
  return PAGES.find((page) => page.path === bare);
}
