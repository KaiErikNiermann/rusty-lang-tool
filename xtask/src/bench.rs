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

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail};
use rlt_cli::coverage::RuleStatus;
use serde_json::{Value, json};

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
const XTASK: &str = "target/release/xtask";
const REMOTE_DIR: &str = "bench-rlt";

/// Prepare the corpora, measure here or on `--remote`, and summarise.
pub fn run(opts: &Options, lt_version: &str) -> Result<()> {
    let version = lt_version.trim_start_matches('v');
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
    for code in &opts.langs {
        let cfg = rlt_lang::config(code).ok_or_else(|| anyhow!("no language config for {code}"))?;
        let dir = out.join(code);
        std::fs::create_dir_all(&dir)?;
        prepare(cfg, opts, &dir)?;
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
    print!("{table}");
    println!("results: {}", out.display());
    Ok(())
}

/// Copy what the workers need to `host` (same relative layout as here), run `bench-lt-run` there
/// under pm, and copy the results back.
fn run_remote(host: &str, run: &RunOptions) -> Result<()> {
    let mut files: Vec<String> = vec![XTASK.into(), WORKER.into(), "resources/segment.srx".into()];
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
        "cd ~/{REMOTE_DIR} && ./{XTASK} bench-lt-run --dir {} --lang {} --lt-version {} --warmup {} --passes {} --java {}{}",
        run.dir.display(),
        run.langs.join(","),
        run.lt_version,
        m.warmup,
        m.passes,
        m.java,
        if m.allow_busy { " --allow-busy" } else { "" }
    );
    crate::run(
        "pm",
        &[
            "run",
            "--ssh",
            host,
            "-t",
            "3h",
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

/// Run the three workers per language, one at a time, and write their raw results and the
/// machine they ran on.
pub fn measure(run: &RunOptions) -> Result<()> {
    let m = &run.measure;
    std::fs::write(
        run.dir.join("machine.json"),
        serde_json::to_string_pretty(&machine(&m.java))?,
    )?;
    let (w, p) = (m.warmup.to_string(), m.passes.to_string());
    for code in &run.langs {
        let cfg = rlt_lang::config(code).ok_or_else(|| anyhow!("no language config for {code}"))?;
        let dir = run.dir.join(code);
        let corpus = dir.join("corpus.jsonl").display().to_string();
        let compiled = dir.join("compiled-rules.txt").display().to_string();
        let runtime = format!("tools/lt-runtime/{}/{}", run.lt_version, cfg.lt_module);
        let jars = format!("{runtime}/bench-classes:{runtime}/*");
        let lt = |mode: &str| -> Vec<String> {
            [
                m.java.as_str(),
                "-cp",
                &jars,
                "LtBench",
                code,
                mode,
                &corpus,
                &compiled,
                &w,
                &p,
            ]
            .map(str::to_owned)
            .to_vec()
        };
        let workers: [(&str, Vec<String>); 3] = [
            (
                "rusty-lang-tool",
                [WORKER, "resources", code, &corpus, &w, &p]
                    .map(str::to_owned)
                    .to_vec(),
            ),
            ("languagetool", lt("full")),
            ("languagetool-restricted", lt("restricted")),
        ];
        for (name, argv) in workers {
            wait_idle(m.allow_busy)?;
            println!("{code}: running {name}");
            let result = run_worker(&argv, &dir.join(format!("{name}.stderr.log")))?;
            std::fs::write(
                dir.join(format!("{name}.json")),
                serde_json::to_string(&result)?,
            )?;
        }
    }
    Ok(())
}

/// Summarise every worker result under `dir` into `summary.json` and `summary.md`; returns the table.
pub fn summarise_dir(dir: &Path, langs: &[String]) -> Result<String> {
    let mut summary = Vec::new();
    for code in langs {
        let texts = read_corpus(&dir.join(code).join("corpus.jsonl"))?;
        for name in ["rusty-lang-tool", "languagetool", "languagetool-restricted"] {
            let path = dir.join(code).join(format!("{name}.json"));
            let mut result: Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
            summary.push(summarise(code, name, &mut result, &texts));
        }
    }
    let summary = Value::Array(summary);
    std::fs::write(
        dir.join("summary.json"),
        serde_json::to_string_pretty(&summary)?,
    )?;
    let table = table(&summary);
    std::fs::write(dir.join("summary.md"), &table)?;
    Ok(table)
}

/// Run `cmd args` and return its stdout and stderr, trimmed (empty if it cannot run).
fn output(cmd: &str, args: &[&str]) -> String {
    Command::new(cmd).args(args).output().map_or_else(
        |_| String::new(),
        |o| {
            let mut s = String::from_utf8_lossy(&o.stdout).into_owned();
            s.push_str(&String::from_utf8_lossy(&o.stderr));
            s.trim().to_owned()
        },
    )
}

/// What was measured: the commit, toolchain and LanguageTool version (taken where it is built).
fn build_info(lt_version: &str) -> Value {
    let dirty = !output("git", &["status", "--porcelain", "--untracked-files=no"]).is_empty();
    let commit = output("git", &["rev-parse", "--short", "HEAD"]);
    json!({
        "date": output("date", &["+%F"]),
        "commit": if dirty { format!("{commit}-dirty") } else { commit },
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
    let synthesizer = rlt_cli::oracle_score::load_synthesizer(cfg)?;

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
    println!(
        "{}: {} of {} converted rules compile ({} without an example, so not in the LT allow-list)",
        cfg.code,
        statuses
            .iter()
            .filter(|s| **s == RuleStatus::Compiled)
            .count(),
        rules.len(),
        compiled_without_example
    );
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
fn read_corpus(path: &Path) -> Result<Vec<(String, usize)>> {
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

/// Fraction of all CPU time spent busy over the next second (`/proc/stat`, every core counted).
fn busy_fraction() -> Result<f64> {
    let sample = || -> Result<(u64, u64)> {
        let stat = std::fs::read_to_string("/proc/stat")?;
        let fields: Vec<u64> = stat
            .lines()
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .skip(1)
            .filter_map(|f| f.parse().ok())
            .collect();
        // user nice system idle iowait irq softirq steal ...: idle and iowait are not busy.
        let idle = fields.get(3).copied().unwrap_or(0) + fields.get(4).copied().unwrap_or(0);
        Ok((fields.iter().sum::<u64>(), idle))
    };
    let (t0, i0) = sample()?;
    std::thread::sleep(std::time::Duration::from_secs(1));
    let (t1, i1) = sample()?;
    let total = t1.saturating_sub(t0).max(1);
    let busy = total.saturating_sub(i1.saturating_sub(i0));
    // Jiffies over one second are small numbers, so the conversion is exact.
    #[allow(clippy::cast_precision_loss)]
    Ok(busy as f64 / total as f64)
}

/// Wait until the machine is idle before a worker starts: other work would show up as checker
/// time. CPU use is sampled each second rather than read from the load average, which still
/// counts the previous worker for a minute after it exits.
fn wait_idle(allow_busy: bool) -> Result<()> {
    let mut busy = busy_fraction()?;
    for _ in 0..IDLE_WAIT_S {
        if busy <= MAX_BUSY || allow_busy {
            return Ok(());
        }
        busy = busy_fraction()?;
    }
    bail!(
        "the CPUs stayed {:.0}% busy (> {:.0}%) for {IDLE_WAIT_S} s; wait for the machine to be idle or pass --allow-busy",
        busy * 100.0,
        MAX_BUSY * 100.0
    )
}

/// Spawn a worker, time spawn-to-ready, and return its result object with `ready_ns` added.
fn run_worker(argv: &[String], stderr_log: &Path) -> Result<Value> {
    let (program, rest) = argv
        .split_first()
        .ok_or_else(|| anyhow!("empty worker command"))?;
    let start = Instant::now();
    let mut child = Command::new(program)
        .args(rest)
        .stdout(Stdio::piped())
        .stderr(std::fs::File::create(stderr_log)?)
        .spawn()
        .with_context(|| format!("spawning {program}"))?;
    let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    let mut lines = BufReader::new(stdout).lines();
    let mut ready_ns = None;
    let mut result = None;
    for line in lines.by_ref() {
        let v: Value = serde_json::from_str(&line?)?;
        if v.get("ready").is_some() {
            ready_ns = Some(start.elapsed().as_nanos());
        } else {
            result = Some(v);
        }
    }
    let status = child.wait()?;
    let (Some(ready_ns), Some(mut result)) = (ready_ns, result) else {
        bail!(
            "{program} exited ({status}) without a result; see {}",
            stderr_log.display()
        );
    };
    result["ready_ns"] = json!(ready_ns);
    Ok(result)
}

/// The `p`th percentile (in percent) of sorted values, by nearest rank.
fn percentile(sorted: &[f64], p: usize) -> f64 {
    let rank = (p * sorted.len())
        .div_ceil(100)
        .clamp(1, sorted.len().max(1));
    sorted.get(rank - 1).copied().unwrap_or(0.0)
}

/// One summary row per kind of text for a worker's result.
fn summarise(code: &str, checker: &str, result: &mut Value, texts: &[(String, usize)]) -> Value {
    let ms = |v: &Value| v.as_f64().unwrap_or(0.0) / 1e6;
    let mut kinds = serde_json::Map::new();
    for kind in ["sentence", "paragraph"] {
        let rows: Vec<(&Value, usize)> = result["texts"]
            .as_array()
            .map(|a| {
                a.iter()
                    .zip(texts)
                    .filter(|(_, t)| t.0 == kind)
                    .map(|(v, t)| (v, t.1))
                    .collect()
            })
            .unwrap_or_default();
        let mut lat: Vec<f64> = rows.iter().map(|(v, _)| ms(&v["median_ns"])).collect();
        lat.sort_by(f64::total_cmp);
        let chars: usize = rows.iter().map(|r| r.1).sum();
        // A corpus has far fewer than 2^52 characters, so the conversion is exact.
        #[allow(clippy::cast_precision_loss)]
        let chars_f = chars as f64;
        let mut tput: Vec<f64> = result["pass_ns"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|p| chars_f / (p[kind].as_f64().unwrap_or(f64::NAN) / 1e9))
                    .collect()
            })
            .unwrap_or_default();
        tput.sort_by(f64::total_cmp);
        kinds.insert(
            kind.to_owned(),
            json!({
                "texts": rows.len(),
                "chars": chars,
                "matches": rows.iter().map(|(v, _)| v["matches"].as_u64().unwrap_or(0)).sum::<u64>(),
                "latency_ms": {"p25": percentile(&lat, 25), "p50": percentile(&lat, 50), "p75": percentile(&lat, 75), "p90": percentile(&lat, 90), "p99": percentile(&lat, 99), "max": lat.last().copied().unwrap_or(0.0)},
                "chars_per_s": {"median": percentile(&tput, 50), "min": tput.first().copied().unwrap_or(0.0), "max": tput.last().copied().unwrap_or(0.0)},
            }),
        );
    }
    json!({
        "language": code,
        "checker": checker,
        "ready_ms": ms(&result["ready_ns"]),
        "load_ms": ms(&result["load_ns"]),
        "first_check_ms": ms(&result["first_check_ns"]),
        "peak_rss_mib": result["peak_rss_bytes"].as_f64().unwrap_or(0.0) / 1_048_576.0,
        "heap_used_after_gc_mib": result.get("heap_used_after_gc_bytes").and_then(Value::as_f64).map(|b| b / 1_048_576.0),
        "active_rules": result.get("active_rules_after"),
        "kinds": Value::Object(kinds),
    })
}

/// A Markdown table of the summary.
fn table(summary: &Value) -> String {
    let mut s = String::from(
        "| lang | checker | ready ms | sentence p50 ms | p90 | p99 | paragraph p50 ms | chars/s (paragraphs) | peak RSS MiB | matches (sentences) |\n|---|---|---|---|---|---|---|---|---|---|\n",
    );
    for r in summary.as_array().into_iter().flatten() {
        let k = |kind: &str, path: [&str; 2]| {
            r["kinds"][kind][path[0]][path[1]].as_f64().unwrap_or(0.0)
        };
        let _ = writeln!(
            s,
            "| {} | {} | {:.0} | {:.2} | {:.2} | {:.2} | {:.2} | {:.0} | {:.0} | {} |",
            r["language"].as_str().unwrap_or_default(),
            r["checker"].as_str().unwrap_or_default(),
            r["ready_ms"].as_f64().unwrap_or(0.0),
            k("sentence", ["latency_ms", "p50"]),
            k("sentence", ["latency_ms", "p90"]),
            k("sentence", ["latency_ms", "p99"]),
            k("paragraph", ["latency_ms", "p50"]),
            k("paragraph", ["chars_per_s", "median"]),
            r["peak_rss_mib"].as_f64().unwrap_or(0.0),
            r["kinds"]["sentence"]["matches"],
        );
    }
    s
}
