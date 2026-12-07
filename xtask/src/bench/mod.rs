//! `bench`: time rusty-lang-tool and LanguageTool on the same texts on this machine.
//!
//! The corpus is LanguageTool's own `<example>` sentences for the language (deduplicated, evenly
//! sampled), checked one by one, and the same sentences joined into paragraphs. Three workers run
//! one after another, each in its own process: the native library (`bench_worker` example of the
//! `rusty-lang-tool` crate), LanguageTool with its default rules, and LanguageTool restricted to
//! the rules we compile (`tools/lt-probe/LtBench.java`). Each worker reports per-text latency,
//! pass totals, load time and peak RSS; this module adds spawn-to-ready time, summarises, and
//! writes everything with the machine setup to `bench/results/<date>-<commit>/`.
//!
//! The workers do different amounts of work, which the results page has to say: see
//! `bench/README.md`.

mod process;
mod scaling;
pub mod summary;

pub use summary::summarise_dir;

/// Rewrite every summary of a results directory: `summary.json`/`.md`, and `scaling.json` when
/// it has a scaling run.
pub fn summarise_all(dir: &Path, langs: &[String]) -> Result<String> {
    let table = summarise_dir(dir, langs)?;
    if dir.join("scaling").is_dir() {
        scaling::summarise(dir, langs)?;
    }
    Ok(table)
}

use process::{run_worker, wait_idle};

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};
use rlt_cli::coverage::RuleStatus;
use serde_json::{Value, json};

use crate::metrics::output;

/// What to run (`cargo xtask bench-lt --help`).
#[derive(Debug, clap::Args)]
pub struct Options {
    /// Languages to measure.
    #[arg(long = "lang", value_delimiter = ',', default_value = "en,de")]
    pub langs: Vec<String>,
    /// Example sentences sampled per language.
    #[arg(long, default_value_t = 1000)]
    pub sentences: usize,
    /// Sentences joined into one paragraph for the paragraph runs.
    #[arg(long, default_value_t = 10)]
    pub paragraph: usize,
    #[command(flatten)]
    pub measure: Measure,
    /// Measure on another machine over ssh (`user@host`): the binaries, artifacts, LanguageTool
    /// jars and corpus are copied to `~/bench-rlt/` there with rsync and the workers run under
    /// `pm run --ssh`. The host needs pm and a Java 21 runtime (`--java`), nothing else.
    #[arg(long)]
    pub remote: Option<String>,
    /// Only rewrite the prepared inputs (corpus, compiled rule list, `rules.json`) of an existing
    /// results directory, measuring nothing: for a run made before a prepared file existed.
    #[arg(long, value_name = "DIR", conflicts_with = "remote")]
    pub prepare_only: Option<PathBuf>,
}

/// How the workers run; shared by `bench-lt` and the `bench-lt-run` step it starts remotely.
#[derive(Debug, Clone, clap::Args)]
pub struct Measure {
    /// Unmeasured passes over the corpus first (JIT and cache warm-up).
    #[arg(long, default_value_t = 3)]
    pub warmup: usize,
    /// Measured passes; per-text latency is the median over these.
    #[arg(long, default_value_t = 5)]
    pub passes: usize,
    /// Measure even when the load average says the machine is busy (numbers are then suspect).
    #[arg(long)]
    pub allow_busy: bool,
    /// The java executable on the machine that measures.
    #[arg(long, default_value = "java")]
    pub java: String,
    /// Worker processes per checker (their spread gives the ranges of memory and start-up time).
    #[arg(long, default_value_t = 3)]
    pub repeats: usize,
    /// Also measure how time and memory grow with text length (`scaling.rs`; slower).
    #[arg(long)]
    pub scaling: bool,
    /// Skip the main corpus and measure only the scaling run (into an existing results directory).
    #[arg(long, requires = "scaling")]
    pub scaling_only: bool,
}

/// `bench-lt-run`: run the workers over a results directory that `bench-lt` prepared.
#[derive(Debug, clap::Args)]
pub struct RunOptions {
    /// The prepared results directory (`bench/results/<date>-<commit>`).
    #[arg(long)]
    pub dir: PathBuf,
    /// Languages to measure (each has a prepared subdirectory).
    #[arg(long = "lang", value_delimiter = ',')]
    pub langs: Vec<String>,
    /// LanguageTool version whose runtime is under `tools/lt-runtime/`.
    #[arg(long)]
    pub lt_version: String,
    #[command(flatten)]
    pub measure: Measure,
}

/// Longest example sentence kept in the corpus, in bytes (a few LT examples are whole paragraphs).
const MAX_SENTENCE: usize = 400;
/// Highest share of all CPU time other work may use when a worker starts (without
/// `--allow-busy`): on 8 cores, one busy core is 12.5%.
const MAX_BUSY: f64 = 0.05;
/// Seconds to wait for the machine to become idle before giving up.
const IDLE_WAIT_S: usize = 300;
const WORKER: &str = "target/release/examples/bench_worker";
/// Harper's worker (English only), measured when it has been built (`bench/harper-worker`).
const HARPER: &str = "bench/harper-worker/target/release/harper_worker";
const HARPER_MANIFEST: &str = "bench/harper-worker/Cargo.toml";
const XTASK: &str = "target/release/xtask";
const REMOTE_DIR: &str = "bench-rlt";

/// Prepare the corpora, measure here or on `--remote`, and summarise.
pub fn run(opts: &Options, lt_version: &str) -> Result<()> {
    let version = lt_version.trim_start_matches('v');
    if let Some(dir) = &opts.prepare_only {
        if !dir.join("build.json").is_file() {
            bail!(
                "{} is not a results directory (no build.json)",
                dir.display()
            );
        }
        for code in &opts.langs {
            let cfg =
                rlt_lang::config(code).ok_or_else(|| anyhow!("no language config for {code}"))?;
            prepare(cfg, opts, &dir.join(code))?;
        }
        return Ok(());
    }
    let build = build_info(version);
    let out = PathBuf::from("bench/results").join(format!(
        "{}-{}",
        build["date"].as_str().unwrap_or("undated"),
        build["commit"].as_str().unwrap_or("unknown")
    ));
    std::fs::create_dir_all(&out)?;
    std::fs::write(
        out.join("build.json"),
        serde_json::to_string_pretty(&build)?,
    )?;
    crate::run(
        "cargo",
        &[
            "build",
            "--release",
            "-p",
            "rusty-lang-tool",
            "--example",
            "bench_worker",
            "-p",
            "xtask",
        ],
    )?;
    if Path::new(HARPER_MANIFEST).is_file() {
        crate::run(
            "cargo",
            &["build", "--release", "--manifest-path", HARPER_MANIFEST],
        )?;
    }
    for code in &opts.langs {
        let cfg = rlt_lang::config(code).ok_or_else(|| anyhow!("no language config for {code}"))?;
        let dir = out.join(code);
        std::fs::create_dir_all(&dir)?;
        prepare(cfg, opts, &dir)?;
        if opts.measure.scaling {
            scaling::prepare(&out, code)?;
        }
        compile_lt_bench(&crate::coverage::ensure_runtime(version, cfg.lt_module)?)?;
    }
    let run = RunOptions {
        dir: out.clone(),
        langs: opts.langs.clone(),
        lt_version: version.to_owned(),
        measure: opts.measure.clone(),
    };
    match &opts.remote {
        Some(host) => run_remote(host, &run)?,
        None => measure(&run)?,
    }
    let table = summarise_dir(&out, &opts.langs)?;
    if opts.measure.scaling {
        scaling::summarise(&out, &opts.langs)?;
    }
    print!("{table}");
    println!("results: {}", out.display());
    Ok(())
}

/// Copy what the workers need to `host` (same relative layout as here), run `bench-lt-run` there
/// under pm, and copy the results back.
fn run_remote(host: &str, run: &RunOptions) -> Result<()> {
    let mut files: Vec<String> = vec![XTASK.into(), WORKER.into(), "resources/segment.srx".into()];
    if Path::new(HARPER).is_file() {
        files.push(HARPER.into());
    }
    for code in &run.langs {
        let cfg = rlt_lang::config(code).ok_or_else(|| anyhow!("no language config for {code}"))?;
        // The library loads only the top-level .rkyv artifacts (not n-gram data or jars).
        for entry in std::fs::read_dir(format!("resources/{code}"))? {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == "rkyv") {
                files.push(path.display().to_string());
            }
        }
        files.push(format!(
            "tools/lt-runtime/{}/{}/",
            run.lt_version, cfg.lt_module
        ));
    }
    files.push(format!("{}/", run.dir.display()));
    let dest = format!("{host}:{REMOTE_DIR}/");
    let mut rsync = vec!["-a", "--relative", "--mkpath"];
    rsync.extend(files.iter().map(String::as_str));
    rsync.push(&dest);
    crate::run("rsync", &rsync)?;
    let m = &run.measure;
    let remote_cmd = format!(
        "cd ~/{REMOTE_DIR} && ./{XTASK} bench-lt-run --dir {} --lang {} --lt-version {} --warmup {} --passes {} --repeats {} --java {}{}{}",
        run.dir.display(),
        run.langs.join(","),
        run.lt_version,
        m.warmup,
        m.passes,
        m.repeats,
        m.java,
        if m.allow_busy { " --allow-busy" } else { "" },
        if m.scaling { " --scaling" } else { "" }
    );
    crate::run(
        "pm",
        &[
            "run",
            "--ssh",
            host,
            "-t",
            "6h",
            "-l",
            "bench-lt",
            "--",
            "sh",
            "-c",
            &remote_cmd,
        ],
    )?;
    let back = format!("{host}:{REMOTE_DIR}/{}/", run.dir.display());
    crate::run("rsync", &["-a", &back, &format!("{}/", run.dir.display())])
}

/// The worker command lines for one language and corpus: our library, LanguageTool (full, and
/// restricted to our compiled rules unless `scaling`), and Harper for English when it is built.
fn workers(
    run: &RunOptions,
    code: &str,
    corpus: &str,
    passes: (usize, usize),
    scaling: bool,
) -> Result<Vec<(&'static str, Vec<String>)>> {
    let m = &run.measure;
    let cfg = rlt_lang::config(code).ok_or_else(|| anyhow!("no language config for {code}"))?;
    let compiled = run
        .dir
        .join(code)
        .join("compiled-rules.txt")
        .display()
        .to_string();
    let runtime = format!("tools/lt-runtime/{}/{}", run.lt_version, cfg.lt_module);
    let jars = format!("{runtime}/bench-classes:{runtime}/*");
    let (w, p) = (passes.0.to_string(), passes.1.to_string());
    let argv = |parts: &[&str]| parts.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let lt = |mode: &str| {
        argv(&[
            &m.java, "-cp", &jars, "LtBench", code, mode, corpus, &compiled, &w, &p,
        ])
    };
    let mut list = vec![
        (
            "rusty-lang-tool",
            argv(&[WORKER, "resources", code, corpus, &w, &p]),
        ),
        ("languagetool", lt("full")),
    ];
    if !scaling {
        list.push(("languagetool-restricted", lt("restricted")));
    }
    if code == "en" && Path::new(HARPER).is_file() {
        list.push(("harper", argv(&[HARPER, code, corpus, &w, &p])));
    }
    Ok(list)
}

/// Run every worker per language, [`Measure::repeats`] times, interleaved (each repeat runs every
/// checker once, so drift over the run hits all of them alike), one process at a time, and write
/// their raw results and the machine they ran on; then the scaling run if asked for.
pub fn measure(run: &RunOptions) -> Result<()> {
    let m = &run.measure;
    std::fs::write(
        run.dir.join("machine.json"),
        serde_json::to_string_pretty(&machine(&m.java))?,
    )?;
    for code in run.langs.iter().filter(|_| !m.scaling_only) {
        let dir = run.dir.join(code);
        let corpus = dir.join("corpus.jsonl").display().to_string();
        for repeat in 0..m.repeats {
            for (name, argv) in workers(run, code, &corpus, (m.warmup, m.passes), false)? {
                wait_idle(m.allow_busy)?;
                println!("{code}: {name}, repeat {}", repeat + 1);
                let result = run_worker(&argv, &dir.join(format!("{name}.r{repeat}.stderr.log")))?;
                std::fs::write(
                    dir.join(format!("{name}.r{repeat}.json")),
                    serde_json::to_string(&result)?,
                )?;
            }
        }
    }
    if m.scaling {
        for code in &run.langs {
            let base = run.dir.join("scaling").join(code);
            for size in scaling::SIZES {
                let corpus = base
                    .join(format!("size-{size}.jsonl"))
                    .display()
                    .to_string();
                for repeat in 0..m.repeats {
                    for (name, argv) in workers(run, code, &corpus, scaling::passes(size), true)? {
                        wait_idle(m.allow_busy)?;
                        println!(
                            "{code}: scaling {size} chars, {name}, repeat {}",
                            repeat + 1
                        );
                        let file = scaling::result_name(name, size, repeat);
                        let log = base.join(file.replace(".json", ".stderr.log"));
                        let result = run_worker(&argv, &log)?;
                        std::fs::write(base.join(file), serde_json::to_string(&result)?)?;
                    }
                }
            }
        }
    }
    Ok(())
}

/// What was measured: the commit, toolchain and LanguageTool version (taken where it is built).
fn build_info(lt_version: &str) -> Value {
    let stamp = crate::metrics::Stamp::now();
    json!({
        "date": stamp.date,
        "commit": stamp.commit,
        "rustc": output("rustc", &["-V"]),
        "languagetool": lt_version,
        "profile": "release build (rusty-lang-tool); default JVM flags (LanguageTool)",
    })
}

/// The machine the workers ran on.
fn machine(java: &str) -> Value {
    let field = |file: &str, key: &str| -> String {
        std::fs::read_to_string(file)
            .unwrap_or_default()
            .lines()
            .find_map(|l| l.strip_prefix(key))
            .map(|l| l.trim_start_matches([' ', '\t', ':']).trim().to_owned())
            .unwrap_or_default()
    };
    let mem_kb: u64 = field("/proc/meminfo", "MemTotal")
        .trim_end_matches("kB")
        .trim()
        .parse()
        .unwrap_or(0);
    json!({
        "time": output("date", &["-Iseconds"]),
        "cpu": field("/proc/cpuinfo", "model name"),
        "logical_cpus": std::thread::available_parallelism().map_or(0, std::num::NonZero::get),
        "memory_gib": mem_kb / 1024 / 1024,
        "kernel": output("uname", &["-r"]),
        "java": output(java, &["-version"]).lines().next().unwrap_or_default(),
        "load_average_at_start": std::fs::read_to_string("/proc/loadavg").unwrap_or_default().trim(),
    })
}

/// Write the corpus and the full ids of the rules we compile; returns their paths.
fn prepare(
    cfg: &'static rlt_lang::LangConfig,
    opts: &Options,
    dir: &Path,
) -> Result<(PathBuf, PathBuf)> {
    let grammar = cfg.grammar_xml_path();
    let examples = rlt_convert::extract_examples(Path::new(&grammar))
        .with_context(|| format!("reading {grammar} (run `cargo xtask fetch-lt`)"))?;
    let rules = rlt_ir::deserialize_rules(&std::fs::read(cfg.grammar_blob_path())?)
        .map_err(|e| anyhow!("decoding {}: {e}", cfg.grammar_blob_path()))?;
    // Only whether a rule can render its suggestions matters here, not which forms it renders.
    let synthesizer = rlt_cli::oracle_score::load_synthesizer(cfg, None)?;

    let statuses: Vec<RuleStatus> = rules
        .iter()
        .map(|r| RuleStatus::of(r, synthesizer.as_ref()))
        .collect();
    let compiled: BTreeSet<&str> = examples
        .iter()
        .filter(|e| statuses.get(e.rule_index) == Some(&RuleStatus::Compiled))
        .map(|e| e.full_id.as_str())
        .collect();
    let with_examples: BTreeSet<usize> = examples.iter().map(|e| e.rule_index).collect();
    let compiled_without_example = (0..rules.len())
        .filter(|i| statuses[*i] == RuleStatus::Compiled && !with_examples.contains(i))
        .count();
    let compiled_rules = statuses
        .iter()
        .filter(|s| **s == RuleStatus::Compiled)
        .count();
    println!(
        "{}: {compiled_rules} of {} converted rules compile ({compiled_without_example} without an \
         example, so not in the LT allow-list)",
        cfg.code,
        rules.len(),
    );
    // What the docs quote as the share of LanguageTool's pattern rules we compile.
    std::fs::write(
        dir.join("rules.json"),
        serde_json::to_string_pretty(&json!({
            "converted": rules.len(),
            "compiled": compiled_rules,
            "compiled_without_example": compiled_without_example,
            "allow_listed": compiled.len(),
        }))? + "\n",
    )?;
    let compiled_path = dir.join("compiled-rules.txt");
    std::fs::write(
        &compiled_path,
        compiled.iter().fold(String::new(), |mut s, id| {
            let _ = writeln!(s, "{id}");
            s
        }),
    )?;

    let mut seen = BTreeSet::new();
    let pool: Vec<&str> = examples
        .iter()
        .map(|e| e.text.trim())
        .filter(|t| !t.is_empty() && t.len() <= MAX_SENTENCE && seen.insert(*t))
        .collect();
    let n = opts.sentences.min(pool.len());
    let sample: Vec<&str> = (0..n).map(|i| pool[i * pool.len() / n.max(1)]).collect();
    let mut lines = String::new();
    for (i, s) in sample.iter().enumerate() {
        writeln!(
            lines,
            "{}",
            json!({"id": format!("s{i}"), "kind": "sentence", "text": s})
        )?;
    }
    for (i, chunk) in sample.chunks(opts.paragraph.max(1)).enumerate() {
        writeln!(
            lines,
            "{}",
            json!({"id": format!("p{i}"), "kind": "paragraph", "text": chunk.join(" ")})
        )?;
    }
    let corpus = dir.join("corpus.jsonl");
    std::fs::write(&corpus, lines)?;
    Ok((corpus, compiled_path))
}

/// `(kind, characters)` per corpus line, in order.
pub(crate) fn read_corpus(path: &Path) -> Result<Vec<(String, usize)>> {
    std::fs::read_to_string(path)?
        .lines()
        .map(|l| {
            let v: Value = serde_json::from_str(l)?;
            Ok((
                v["kind"].as_str().unwrap_or_default().to_owned(),
                v["text"].as_str().unwrap_or_default().chars().count(),
            ))
        })
        .collect()
}

/// Compile `LtBench.java` against `runtime` once.
fn compile_lt_bench(runtime: &Path) -> Result<PathBuf> {
    let classes = runtime.join("bench-classes");
    let src = Path::new("tools/lt-probe/LtBench.java");
    let class = classes.join("LtBench.class");
    let fresh = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if fresh(&class).is_some() && fresh(&class) >= fresh(src) {
        return Ok(classes);
    }
    let status = Command::new("javac")
        .args(["-d"])
        .arg(&classes)
        .arg("-cp")
        .arg(format!("{}/*", runtime.display()))
        .arg(src)
        .status()
        .context("spawning javac")?;
    if !status.success() {
        bail!("javac failed on {}", src.display());
    }
    Ok(classes)
}
