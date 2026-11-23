/**
 * Every page of the site, in reading order. The sidebar, the page titles, the previous/next links and
 * the search palette all read this list. A page with a `task` is a stub: the docs layout puts an
 * under-construction notice naming that board task under its title.
 */

export interface NavPage {
  readonly title: string;
  /** Route without the base path, as `resolve()` takes it. */
  readonly path: string;
  /** One line for the palette and the overview cards. */
  readonly summary: string;
  /** The backlog task that will fill the page in; absent for a finished page. */
  readonly task?: string;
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
        task: "TASK-5",
      },
      {
        title: "Native Rust API",
        path: "/docs/using/native-api",
        summary: "A Rust API for native programs",
        task: "TASK-6",
      },
      {
        title: "Server and protocol",
        path: "/docs/using/server",
        summary: "A network entry point for other languages and LanguageTool clients",
        task: "TASK-6.3",
      },
      {
        title: "C FFI",
        path: "/docs/using/ffi",
        summary: "A C interface to the engine",
        task: "TASK-6.4",
      },
      {
        title: "Installing",
        path: "/docs/using/installing",
        summary: "Getting the packages from npm and crates.io",
        task: "TASK-7",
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
        task: "TASK-4.3",
      },
      {
        title: "Rules and the IR",
        path: "/docs/how-it-works/rules-and-ir",
        summary: "Converting LanguageTool rules to the intermediate representation",
        task: "TASK-4.3",
      },
      {
        title: "The matcher",
        path: "/docs/how-it-works/matcher",
        summary: "How the IR matcher runs a rule over a sentence",
        task: "TASK-4.3",
      },
      {
        title: "The native engine",
        path: "/docs/how-it-works/native-engine",
        summary: "Tokenizer, tagger, disambiguation and synthesis",
        task: "TASK-4.4",
      },
      {
        title: "Artifacts",
        path: "/docs/how-it-works/artifacts",
        summary: "The per-language files the engine loads, and their formats",
        task: "TASK-4.4",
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
        task: "TASK-4.5",
      },
      {
        title: "Known gaps",
        path: "/docs/fidelity/known-gaps",
        summary: "Where the output still differs from LanguageTool",
        task: "TASK-4.5",
      },
      {
        title: "Benchmarks",
        path: "/docs/fidelity/benchmarks",
        summary: "Coverage and speed against LanguageTool on the same texts",
        task: "TASK-4.7",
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
        task: "TASK-4.6",
      },
      {
        title: "Gates and rules",
        path: "/docs/contributing/gates",
        summary: "The checks every change passes, including the semgrep rules",
        task: "TASK-4.6",
      },
      {
        title: "Adding a language",
        path: "/docs/contributing/adding-a-language",
        summary: "What wiring a new language into the build involves",
        task: "TASK-4.6",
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
        task: "TASK-4.8",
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
        task: "TASK-7.4",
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
