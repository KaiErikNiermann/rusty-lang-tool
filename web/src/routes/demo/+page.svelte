<script lang="ts">
  import { onMount } from "svelte";
  import type * as Monaco from "monaco-editor";
  import {
    createChecker,
    RltError,
    type Checker,
    type CheckResult,
    type Diagnostic,
    type LanguageInfo,
    type Level,
    type LoadState,
    type Track,
  } from "rusty-lang-tool";
  import { attachChecker, type MonacoBinding } from "rusty-lang-tool/monaco";

  import {
    ARTIFACT_BASE_URL,
    DEFAULT_LANG,
    DEFAULT_LEVEL,
    DEFAULT_TRACK,
    LEVEL_STORAGE_KEY,
    MANIFEST_URL,
    SAMPLE_TEXT,
    TRACK_STORAGE_KEY,
  } from "#lib/config.js";
  import { loadMonaco, RLT_THEME } from "#lib/editor/monaco.js";
  import DownloadProgress from "#lib/ui/DownloadProgress.svelte";
  import DownloadTrackToggle from "#lib/ui/DownloadTrackToggle.svelte";
  import ErrorBanner from "#lib/ui/ErrorBanner.svelte";
  import FindingsPanel from "#lib/ui/FindingsPanel.svelte";
  import LanguagePicker from "#lib/ui/LanguagePicker.svelte";
  import LevelToggle from "#lib/ui/LevelToggle.svelte";

  let editorEl: HTMLDivElement;

  let languages = $state<readonly LanguageInfo[]>([]);
  let currentLang = $state(DEFAULT_LANG);
  // Which download track the load uses (persisted across visits). Read from localStorage in onMount.
  let currentTrack = $state<Track>(DEFAULT_TRACK);
  // Which rules run (persisted like the track).
  let currentLevel = $state<Level>(DEFAULT_LEVEL);
  let busy = $state(true);
  let ready = $state(false);
  let loadState = $state<LoadState>({ kind: "idle" });
  let errorMessage = $state<string | null>(null);
  /** Whether retrying can help: the library fixes it per error code (an unsupported browser cannot). */
  let errorRetryable = $state(true);
  // The latest result that still matches the editor text (the binding drops stale ones).
  let result = $state<CheckResult | null>(null);
  const diagnostics = $derived<Diagnostic[]>(result?.diagnostics ?? []);
  const findingCount = $derived(diagnostics.length);

  // The cascade layers active for the current language — L3 is shown when it ships a confusion model.
  const activeLayers = $derived(
    languages.find((l) => l.code === currentLang)?.layers.includes("confusion")
      ? "L1 spelling · L2 grammar · L3 confusion"
      : "L1 spelling · L2 grammar",
  );

  // Non-reactive engine handles (set once in onMount).
  let editor: Monaco.editor.IStandaloneCodeEditor | undefined;
  let checker: Checker | undefined;
  let binding: MonacoBinding | undefined;

  function fixOne(diag: Diagnostic, replacement: string) {
    binding?.applySuggestion(diag, diag.suggestions.findIndex((s) => s.replacement === replacement));
  }

  async function selectLanguage(code: string, rebuild = false) {
    if (!checker || !editor) return;
    const previous = currentLang;
    // Highlight the picked language at once (the artifact swap can take a beat) and revert if it fails.
    currentLang = code;
    busy = true;
    errorMessage = null;
    // The first layer to come online makes the editor interactive; the binding re-checks on every
    // layer by itself, so later layers' findings appear as they arrive.
    let lit = false;
    const onLayer = () => {
      if (lit) return;
      lit = true;
      ready = true;
      busy = false;
      const sample = SAMPLE_TEXT[code];
      if (sample !== undefined) editor?.getModel()?.setValue(sample);
    };
    try {
      await checker.load(code, { onLayer, rebuild, track: currentTrack });
    } catch (err) {
      // A newer selection aborts this one and owns `busy` from here on; nothing to show.
      if (err instanceof RltError && err.code === "aborted") return;
      // Keep the language if a staged load already made spelling usable.
      if (!lit) currentLang = previous;
      errorMessage = err instanceof Error ? err.message : String(err);
      errorRetryable = !(err instanceof RltError) || err.retryable;
    }
    busy = false;
  }

  function remember(key: string, value: string) {
    try {
      localStorage.setItem(key, value);
    } catch {
      /* private mode / disabled storage — the choice just won't persist */
    }
  }

  function selectLevel(level: Level) {
    currentLevel = level;
    remember(LEVEL_STORAGE_KEY, level);
    void binding?.setLevel(level);
  }

  // Switch download track: persist the choice and rebuild the current language so the new path runs
  // (codec + progressive-vs-monolithic differ). Re-fetches only the bytes not already cached.
  function selectTrack(track: Track) {
    if (track === currentTrack) return;
    currentTrack = track;
    remember(TRACK_STORAGE_KEY, track);
    void selectLanguage(currentLang, true);
  }

  onMount(() => {
    let disposed = false;
    const unsubscribers: (() => void)[] = [];

    // Render hover / suggest / quick-fix widgets into a body-level node so the rounded editor frame's
    // `overflow-hidden` can't clip them (e.g. hovering an error on the first line). `fixedOverflowWidgets`
    // makes them position:fixed; the explicit dom node guarantees they live outside the clipped frame.
    const overflowWidgets = document.createElement("div");
    overflowWidgets.className = "monaco-editor rlt-overflow-widgets";
    document.body.append(overflowWidgets);

    (async () => {
      const monaco = await loadMonaco();
      if (disposed) return;
      editor = monaco.editor.create(editorEl, {
        value: "",
        language: "plaintext",
        theme: RLT_THEME,
        automaticLayout: true,
        minimap: { enabled: false },
        fontFamily: "IBM Plex Mono, ui-monospace, monospace",
        fontSize: 15,
        lineNumbers: "on",
        wordWrap: "on",
        padding: { top: 16, bottom: 16 },
        scrollBeyondLastLine: false,
        renderLineHighlight: "none",
        overviewRulerLanes: 2,
        fixedOverflowWidgets: true,
        overflowWidgetsDomNode: overflowWidgets,
      });

      // Restore the saved choices before the first load picks a plan.
      try {
        const saved = localStorage.getItem(TRACK_STORAGE_KEY);
        if (saved === "reliable" || saved === "fast") currentTrack = saved;
        if (localStorage.getItem(LEVEL_STORAGE_KEY) === "picky") currentLevel = "picky";
      } catch {
        /* storage unavailable — fall back to the defaults */
      }

      try {
        checker = await createChecker({
          manifest: MANIFEST_URL,
          sources: [ARTIFACT_BASE_URL],
          track: currentTrack,
          persistStorage: true,
        });
        if (disposed) return checker.dispose();
        languages = checker.languages;
        unsubscribers.push(checker.state.subscribe((s) => (loadState = s)));
        binding = attachChecker(monaco, editor, checker, {
          level: currentLevel,
          onError: (err) => console.error("check failed", err),
        });
        unsubscribers.push(binding.results.subscribe((r) => (result = r)));
        await selectLanguage(DEFAULT_LANG);
      } catch (err) {
        errorMessage = err instanceof Error ? err.message : String(err);
        errorRetryable = !(err instanceof RltError) || err.retryable;
        busy = false;
      }
    })();

    return () => {
      disposed = true;
      for (const u of unsubscribers) u();
      binding?.dispose();
      checker?.dispose();
      editor?.dispose();
      overflowWidgets.remove();
    };
  });
</script>

<div class="demo-stage flex flex-col gap-4 rounded-lg p-4 font-sans text-zinc-200 sm:p-6">
  <header class="flex flex-col gap-1">
    <h1 class="text-xl font-semibold tracking-tight text-white">
      rusty-lang-tool
      <span class="ml-1 font-mono text-xs font-normal text-zinc-500">· runs entirely in your browser</span>
    </h1>
    <p class="text-sm text-zinc-400">
      Spelling + grammar checking with LanguageTool's rules, compiled to WebAssembly. No login, no
      servers, no telemetry — the language model is fetched once and cached locally.
    </p>
  </header>

  {#if languages.length > 0}
    <div class="flex flex-wrap items-center justify-between gap-3">
      <LanguagePicker {languages} current={currentLang} {busy} onselect={selectLanguage} />
      <div class="flex flex-wrap items-center gap-x-4 gap-y-2">
        <LevelToggle current={currentLevel} {busy} onselect={selectLevel} />
        <DownloadTrackToggle current={currentTrack} {busy} onselect={selectTrack} />
      </div>
    </div>
  {/if}

  <DownloadProgress state={loadState} />

  {#if errorMessage}
    <ErrorBanner
      message={errorMessage}
      onretry={errorRetryable ? () => selectLanguage(currentLang) : undefined}
    />
  {/if}

  <div class="flex gap-3">
    <div class="relative flex-1 overflow-hidden rounded-lg border border-white/10">
      <div
        bind:this={editorEl}
        class="h-[60vh] w-full transition duration-200"
        class:blur-[2px]={busy}
        class:opacity-50={busy}
        class:pointer-events-none={busy}
      ></div>
      {#if busy}
        <div class="pointer-events-none absolute inset-0 flex items-center justify-center">
          <span
            class="flex items-center gap-2 rounded-md bg-black/60 px-3 py-1.5 text-xs text-zinc-200 backdrop-blur-xs"
          >
            <span
              class="h-3 w-3 animate-spin rounded-full border-2 border-white/30 border-t-white/90"
            ></span>
            Loading {languages.find((l) => l.code === currentLang)?.label ?? "language"}…
          </span>
        </div>
      {/if}
    </div>

    {#if ready}
      <FindingsPanel
        {diagnostics}
        onfix={fixOne}
        onfixall={() => binding?.applyAll()}
        onreveal={(d) => binding?.reveal(d)}
      />
    {/if}
  </div>

  <footer class="flex items-center justify-between text-xs text-zinc-500">
    <span>
      {#if ready}
        {findingCount}
        {findingCount === 1 ? "issue" : "issues"} · open the findings panel, or press
        <kbd class="rounded-sm bg-white/10 px-1">Ctrl</kbd>+<kbd class="rounded-sm bg-white/10 px-1">.</kbd>
        in the editor
      {:else if !errorMessage}
        Loading the engine…
      {/if}
    </span>
    <span class="font-mono">{activeLayers}</span>
  </footer>
</div>
