/**
 * Build-time data for versioned docs: which commit the site describes, and the line ranges of every
 * source reference the pages make.
 *
 * The docs link to source with `<Src path="…" item="…" />` (`src/lib/site/Src.svelte`). Line numbers
 * written by hand go stale as the code moves, so pages name an item instead (a Rust function, type or
 * method, or a literal line of text), and this plugin resolves each one against the checkout being
 * built. The links point at that commit, so they keep pointing at the code the page describes. A
 * reference that no longer resolves (a renamed function, a deleted file) fails the build.
 *
 * Two virtual modules: `virtual:docs-version` (the commit, its date, the LanguageTool version and the
 * artifact release) and `virtual:source-refs` (each reference's resolved range).
 */
import { execFileSync } from "node:child_process";
import { readFileSync, readdirSync } from "node:fs";
import { fileURLToPath } from "node:url";

import type { Element, Root, RootContent } from "hast";
import { fromHtml } from "hast-util-from-html";
import type { Plugin, ViteDevServer } from "vite";
import { Language, Parser, type Node } from "web-tree-sitter";

import {
  GITHUB_REPO,
  refKey,
  type DocsVersion,
  type ResolvedRef,
  type SourceRefSpec,
} from "./src/lib/site/source.ts";

const WEB = fileURLToPath(new URL(".", import.meta.url));
const REPO_ROOT = fileURLToPath(new URL("..", import.meta.url));
/** Where pages that may hold references live. */
const SCAN_DIRS = ["src/routes", "src/lib"];
/** The component itself names `<Src …>` in its comments and messages. */
const SRC_COMPONENT = "src/lib/site/Src.svelte";

interface FoundRef {
  readonly spec: SourceRefSpec;
  /** The page it was written in, for error messages. */
  readonly from: string;
}

function git(...args: string[]): string {
  return execFileSync("git", args, { cwd: REPO_ROOT, encoding: "utf8" }).trim();
}

function readVersion(): DocsVersion {
  const commit = process.env.GITHUB_SHA ?? git("rev-parse", "HEAD");
  const xtask = readFileSync(`${REPO_ROOT}/xtask/src/main.rs`, "utf8");
  const lt = /^const LT_VERSION: &str = "([^"]+)";$/m.exec(xtask)?.[1];
  if (lt === undefined) throw new Error("source-refs: no `const LT_VERSION` in xtask/src/main.rs");
  return {
    repo: GITHUB_REPO,
    commit,
    date: git("show", "-s", "--format=%cs", commit),
    dirty: process.env.GITHUB_SHA === undefined && git("status", "--porcelain") !== "",
    ltVersion: lt,
    artifactTag: process.env.RLT_ARTIFACT_TAG ?? null,
  };
}

// --- finding the references --------------------------------------------------------------------

/** Every `<Src>` element in a parsed page. An HTML parser lower-cases the tag name. */
function srcElements(node: Root | RootContent): Element[] {
  if (!("children" in node)) return [];
  const own = node.type === "element" && node.tagName === "src" ? [node] : [];
  return [...own, ...node.children.flatMap((child) => srcElements(child))];
}

function attribute(element: Element, name: string, from: string): string | undefined {
  const value = element.properties[name];
  if (value === undefined) return undefined;
  const text = String(value);
  if (text.startsWith("{")) {
    throw new Error(`${from}: <Src ${name}={…}> must be a plain string, so the build can resolve it`);
  }
  return text;
}

function refsIn(from: string): FoundRef[] {
  const page = fromHtml(readFileSync(`${WEB}/${from}`, "utf8"), { fragment: true });
  const refs: FoundRef[] = [];
  for (const element of srcElements(page)) {
    const path = attribute(element, "path", from);
    if (path === undefined) continue;
    const item = attribute(element, "item", from);
    const find = attribute(element, "find", from);
    refs.push({ from, spec: { path, ...(item !== undefined && { item }), ...(find !== undefined && { find }) } });
  }
  return refs;
}

/** Every `<Src …>` in the docs sources. */
function scanRefs(): Map<string, FoundRef> {
  const pages = SCAN_DIRS.flatMap((dir) => {
    const files = readdirSync(`${WEB}/${dir}`, { recursive: true, encoding: "utf8" });
    return files.filter((rel) => rel.endsWith(".md") || rel.endsWith(".svelte")).map((rel) => `${dir}/${rel}`);
  });
  const found = pages.filter((from) => from !== SRC_COMPONENT).flatMap((from) => refsIn(from));
  return new Map(found.map((ref) => [refKey(ref.spec), ref]));
}

// --- resolving them -----------------------------------------------------------------------------

/** Rust items that have a `name` field. */
const NAMED = new Set([
  "function_item",
  "function_signature_item",
  "struct_item",
  "enum_item",
  "union_item",
  "trait_item",
  "type_item",
  "const_item",
  "static_item",
  "mod_item",
  "macro_definition",
  "enum_variant",
  "field_declaration",
]);
const CONTAINERS = new Set(["trait_item", "mod_item", "enum_item", "struct_item"]);

/** The name a container gives its members: an impl's self type (path and generics dropped), or its name. */
function containerName(node: Node): string | undefined {
  if (node.type === "impl_item") {
    const type = node.childForFieldName("type")?.text;
    if (type === undefined) return undefined;
    const bare = type.includes("<") ? type.slice(0, type.indexOf("<")) : type;
    return bare.split("::").at(-1);
  }
  return CONTAINERS.has(node.type) ? node.childForFieldName("name")?.text : undefined;
}

/** The nearest container around `node`, by name. */
function ownerOf(node: Node): string | undefined {
  for (let up = node.parent; up !== null; up = up.parent) {
    const owner = containerName(up);
    if (owner !== undefined) return owner;
  }
  return undefined;
}

/** Items named by `item`: `name`, or `Container::name` for a member of an impl, trait, module or enum. */
function findRustItem(root: Node, item: string): Node[] {
  const parts = item.split("::");
  const name = parts.at(-1);
  const container = parts.length > 1 ? parts.at(-2) : undefined;
  const named = (node: Node): Node[] => {
    const own =
      NAMED.has(node.type) &&
      node.childForFieldName("name")?.text === name &&
      (container === undefined || ownerOf(node) === container)
        ? [node]
        : [];
    return [...own, ...node.namedChildren.flatMap((child) => (child === null ? [] : named(child)))];
  };
  return named(root);
}

function lineOf(text: string, needle: string, where: string): number {
  const lines: number[] = [];
  for (const [index, line] of text.split("\n").entries()) {
    if (line.includes(needle)) lines.push(index + 1);
  }
  const [only] = lines;
  if (only === undefined || lines.length > 1) {
    const seen = lines.length === 0 ? "no line" : `lines ${lines.join(", ")}`;
    throw new Error(`${where}: find=${JSON.stringify(needle)} is on ${seen}; it must be on exactly one`);
  }
  return only;
}

/** Resolves references one at a time against the tracked files of the checkout. */
class Resolver {
  private readonly tracked = new Set(git("ls-files").split("\n"));

  private constructor(private readonly parser: Parser) {}

  static async create(): Promise<Resolver> {
    await Parser.init();
    const parser = new Parser();
    parser.setLanguage(await Language.load(`${WEB}/node_modules/tree-sitter-rust/tree-sitter-rust.wasm`));
    return new Resolver(parser);
  }

  private isDirectory(path: string): boolean {
    const prefix = path.endsWith("/") ? path : `${path}/`;
    return [...this.tracked].some((file) => file.startsWith(prefix));
  }

  resolve({ spec, from }: FoundRef): ResolvedRef {
    const where = `${from}: <Src path="${spec.path}">`;
    if (!this.tracked.has(spec.path)) {
      if (spec.item === undefined && spec.find === undefined && this.isDirectory(spec.path)) return { kind: "tree" };
      throw new Error(`${where}: no tracked file ${spec.path} at this commit`);
    }
    const text = readFileSync(`${REPO_ROOT}/${spec.path}`, "utf8");
    if (spec.item !== undefined) return this.item(text, spec.path, spec.item, where);
    if (spec.find === undefined) return { kind: "blob" };
    const line = lineOf(text, spec.find, where);
    return { kind: "blob", start: line, end: line };
  }

  private item(text: string, path: string, item: string, where: string): ResolvedRef {
    if (!path.endsWith(".rs")) throw new Error(`${where}: item= works in Rust files only; use find=`);
    const tree = this.parser.parse(text);
    if (tree === null) throw new Error(`${where}: tree-sitter could not parse ${path}`);
    const hits = findRustItem(tree.rootNode, item);
    const [hit] = hits;
    if (hit === undefined || hits.length > 1) {
      throw new Error(`${where}: ${String(hits.length)} items match item="${item}"; it must name exactly one`);
    }
    return { kind: "blob", start: hit.startPosition.row + 1, end: hit.endPosition.row + 1 };
  }
}

async function resolveAll(refs: Map<string, FoundRef>): Promise<Record<string, ResolvedRef>> {
  const resolver = await Resolver.create();
  return Object.fromEntries([...refs].map(([key, ref]) => [key, resolver.resolve(ref)]));
}

// --- the plugin ---------------------------------------------------------------------------------

const VERSION_ID = "virtual:docs-version";
const REFS_ID = "virtual:source-refs";

export function sourceRefs(): Plugin {
  let server: ViteDevServer | undefined;
  return {
    name: "rlt-source-refs",
    configureServer(dev) {
      server = dev;
    },
    resolveId(id) {
      return id === VERSION_ID || id === REFS_ID ? `\0${id}` : undefined;
    },
    async load(id) {
      if (id === `\0${VERSION_ID}`) return `export default ${JSON.stringify(readVersion())};`;
      if (id !== `\0${REFS_ID}`) return;
      return `export default ${JSON.stringify(await resolveAll(scanRefs()))};`;
    },
    // A page that gains or changes a reference needs the map rebuilt, and every component reading
    // it reloaded, so the dev server reloads the page.
    async handleHotUpdate({ file, read }) {
      const dev = server;
      if (dev === undefined || !(file.endsWith(".md") || file.endsWith(".svelte"))) return;
      const text = await read();
      if (!text.includes("<Src")) return;
      const module = dev.moduleGraph.getModuleById(`\0${REFS_ID}`);
      if (module !== undefined) dev.moduleGraph.invalidateModule(module);
      dev.ws.send({ type: "full-reload" });
      return [];
    },
  };
}
