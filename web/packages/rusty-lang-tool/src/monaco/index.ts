// `rusty-lang-tool/monaco`: binds a checker to a Monaco editor. Monaco is passed in, never imported,
// so the package does not pull it into a page that does not use it.

import type * as Monaco from "monaco-editor";

import type { Checker } from "../client.js";
import { levelOf, toRltError, type RltError } from "../errors.js";
import { planFixes, type TextEdit } from "../fixes.js";
import { Store, type Readable } from "../observable.js";
import type { CheckResult, Diagnostic, Level, Range } from "../types.js";

type MonacoApi = typeof Monaco;
type Model = Monaco.editor.ITextModel;

/** The editor range of UTF-16 `range` in `model`. */
export function toRange(model: Model, range: Range): Monaco.IRange {
  const start = model.getPositionAt(range.start);
  const end = model.getPositionAt(range.end);
  return { startLineNumber: start.lineNumber, startColumn: start.column, endLineNumber: end.lineNumber, endColumn: end.column };
}

/** Default marker severity: word-level findings as warnings, structural ones as info. */
export function defaultSeverity(monaco: MonacoApi, d: Diagnostic): Monaco.MarkerSeverity {
  switch (d.source) {
    case "Spelling":
    case "Statistical":
      return monaco.MarkerSeverity.Warning;
    case "Grammar":
    case "Neural":
      return monaco.MarkerSeverity.Info;
  }
}

export interface MarkerOptions {
  /** Marker owner and `source`; default `"rlt"`. */
  owner?: string;
  severity?: (monaco: MonacoApi, d: Diagnostic) => Monaco.MarkerSeverity;
}

/** Markers for `result`, which must have been computed on the model's current text. */
export function toMarkers(monaco: MonacoApi, model: Model, result: CheckResult, options: MarkerOptions = {}): Monaco.editor.IMarkerData[] {
  const severity = options.severity ?? defaultSeverity;
  return result.diagnostics.map((d) => ({
    ...toRange(model, d.range),
    message: d.message || d.code,
    severity: severity(monaco, d),
    code: `${d.source}/${d.code}`,
    source: options.owner ?? "rlt",
  }));
}

export interface AttachOptions extends MarkerOptions {
  /** Delay after the last edit before checking, in ms; default 300. */
  debounceMs?: number;
  /** Which rules run; default `"default"`. {@link MonacoBinding.setLevel} changes it. */
  level?: Level;
  /** Register quick fixes for the editor's model; default `true`. */
  codeActions?: boolean;
  /** Failed checks (default: ignored, since the next edit checks again). */
  onError?: (err: RltError) => void;
}

/** A checker bound to an editor. */
export interface MonacoBinding {
  /** The latest result that still matches the editor text, or `null`. */
  readonly results: Readable<CheckResult | null>;
  /** Check now instead of after the debounce. */
  checkNow(): Promise<void>;
  /** Use `level` from now on, and check again if it changed. */
  setLevel(level: Level): Promise<void>;
  /** Apply suggestion `index` of `d` as one undoable edit; `false` if the text changed since the check. */
  applySuggestion(d: Diagnostic, index?: number): boolean;
  /** Apply every diagnostic's first suggestion as one undoable edit; returns how many were applied. */
  applyAll(): number;
  /** Scroll to `d` and select it. */
  reveal(d: Diagnostic): void;
  /** Stop checking, remove markers and quick fixes. */
  dispose(): void;
}

const rangeKey = (r: Monaco.IRange) => `${r.startLineNumber}:${r.startColumn}:${r.endLineNumber}:${r.endColumn}`;

/**
 * Check the editor's text as it changes and show the findings as markers with quick fixes.
 *
 * Results that arrive after a newer edit are dropped, and the binding re-checks when the checker
 * gets a new layer or language.
 */
export function attachChecker(
  monaco: MonacoApi,
  editor: Monaco.editor.IStandaloneCodeEditor,
  checker: Checker,
  options: AttachOptions = {},
): MonacoBinding {
  const owner = options.owner ?? "rlt";
  const results = new Store<CheckResult | null>(null);
  const byRange = new Map<string, Diagnostic>();
  let level = levelOf(options.level);
  let timer: ReturnType<typeof setTimeout> | undefined;
  let seq = 0;
  let disposed = false;

  /** The result, if it still describes `model`'s text. */
  const current = (model: Model | null): CheckResult | null => {
    const r = results.get();
    return model && r && model.getValue() === r.text ? r : null;
  };

  const show = (model: Model, result: CheckResult | null) => {
    byRange.clear();
    const markers = result ? toMarkers(monaco, model, result, options) : [];
    for (const [i, m] of markers.entries()) {
      const d = result?.diagnostics[i];
      if (d) byRange.set(rangeKey(m), d);
    }
    monaco.editor.setModelMarkers(model, owner, markers);
    results.set(result);
  };

  async function checkNow(): Promise<void> {
    clearTimeout(timer);
    const model = editor.getModel();
    if (disposed || !model || checker.language === null) return;
    const text = model.getValue();
    const mine = ++seq;
    try {
      const result = await checker.check(text, { level });
      if (disposed || mine !== seq || editor.getModel() !== model || model.getValue() !== text) return;
      show(model, result);
    } catch (err) {
      const e = toRltError(err, "check-failed");
      if (mine === seq && e.code !== "disposed") options.onError?.(e);
    }
  }

  const schedule = () => {
    clearTimeout(timer);
    timer = setTimeout(() => void checkNow(), options.debounceMs ?? 300);
  };

  const edits = (model: Model, list: readonly TextEdit[]) =>
    list.map((e) => ({ range: toRange(model, e), text: e.text }));

  const disposables: Monaco.IDisposable[] = [
    editor.onDidChangeModelContent(schedule),
    editor.onDidChangeModel((e) => {
      const old = e.oldModelUrl ? monaco.editor.getModel(e.oldModelUrl) : null;
      if (old) monaco.editor.setModelMarkers(old, owner, []);
      results.set(null);
      void checkNow();
    }),
  ];
  const unsubscribe = checker.events.subscribe((e) => {
    if (e.type === "layer") void checkNow();
  });

  if (options.codeActions ?? true) {
    disposables.push(
      monaco.languages.registerCodeActionProvider("*", {
        provideCodeActions(model, _range, context) {
          if (model !== editor.getModel()) return { actions: [], dispose() {} };
          const actions: Monaco.languages.CodeAction[] = [];
          const edit = (list: { range: Monaco.IRange; text: string }[]) => ({
            edits: list.map((x) => ({ resource: model.uri, versionId: model.getVersionId(), textEdit: x })),
          });
          for (const marker of context.markers) {
            const d = marker.source === owner ? byRange.get(rangeKey(marker)) : undefined;
            if (!d) continue;
            for (const [i, s] of d.suggestions.entries()) {
              actions.push({
                // The word alone: the quick-fix menu already says it replaces, and Monaco cuts long titles.
                title: `"${s.replacement}"`,
                kind: "quickfix",
                diagnostics: [marker],
                isPreferred: i === 0,
                edit: edit([{ range: marker, text: s.replacement }]),
              });
            }
          }
          const result = current(model);
          const all = result ? planFixes(result.diagnostics) : [];
          if (all.length > 1) {
            actions.push({ title: `Fix all (${all.length})`, kind: "quickfix", edit: edit(edits(model, all)) });
          }
          return { actions, dispose() {} };
        },
      }),
    );
  }

  void checkNow();

  return {
    results,
    checkNow,
    async setLevel(next) {
      const wanted = levelOf(next);
      if (wanted === level) return;
      level = wanted;
      await checkNow();
    },
    applySuggestion(d, index = 0) {
      const model = editor.getModel();
      const s = d.suggestions[index];
      if (!model || !s || !current(model)) return false;
      model.pushEditOperations([], [{ range: toRange(model, d.range), text: s.replacement }], () => null);
      void checkNow();
      return true;
    },
    applyAll() {
      const model = editor.getModel();
      const result = current(model);
      if (!model || !result) return 0;
      const list = planFixes(result.diagnostics);
      if (list.length > 0) {
        model.pushEditOperations([], edits(model, list), () => null);
        void checkNow();
      }
      return list.length;
    },
    reveal(d) {
      const model = editor.getModel();
      if (!model || !current(model)) return;
      const range = toRange(model, d.range);
      editor.revealRangeInCenter(range);
      editor.setSelection(range);
      editor.focus();
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      clearTimeout(timer);
      unsubscribe();
      for (const x of disposables) x.dispose();
      const model = editor.getModel();
      if (model) monaco.editor.setModelMarkers(model, owner, []);
      results.set(null);
    },
  };
}

