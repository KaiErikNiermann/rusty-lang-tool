//! `build-chunker`: the English chunker artifact (`resources/en/chunker.rkyv`) from the OpenNLP 1.5
//! model jars in LanguageTool's runtime.

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use rlt_chunk::build::Package;

/// The models `EnglishChunker` loads (EnglishChunker.java:44-46): jar in the runtime, model inside.
const MODELS: [(&str, &str); 3] = [
    ("opennlp-tokenize-models-1.5.jar", "en-token.bin"),
    ("opennlp-postag-models-1.5.jar", "en-pos-maxent.bin"),
    ("opennlp-chunk-models-1.5.jar", "en-chunker.bin"),
];

/// Every entry of a zip archive, by name.
fn unzip(bytes: &[u8], what: &str) -> Result<Package> {
    let mut archive =
        zip::ZipArchive::new(Cursor::new(bytes)).with_context(|| format!("{what}: not a zip"))?;
    let mut out = Package::new();
    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        if file.is_dir() {
            continue;
        }
        let name = file.name()?.into_owned();
        let mut data = Vec::with_capacity(usize::try_from(file.size()).unwrap_or(0));
        file.read_to_end(&mut data)
            .with_context(|| format!("{what}: reading {name}"))?;
        out.insert(name, data);
    }
    Ok(out)
}

/// The model package `model` inside `jar`.
fn model_package(jar: &Path, model: &str) -> Result<Package> {
    let bytes = std::fs::read(jar).with_context(|| format!("reading {}", jar.display()))?;
    let mut jar_entries = unzip(&bytes, &jar.display().to_string())?;
    let bin = jar_entries
        .remove(model)
        .with_context(|| format!("{} has no {model}", jar.display()))?;
    unzip(&bin, model)
}

/// Builds `resources/<lang>/chunker.rkyv` for `cfg` (only English has a chunker).
pub(crate) fn build(
    cfg: &'static rlt_lang::LangConfig,
    version: &str,
    runtime: Option<PathBuf>,
) -> Result<()> {
    if cfg.code != "en" {
        bail!(
            "only English has a chunker in LanguageTool (EnglishChunker); got {}",
            cfg.code
        );
    }
    let runtime = match runtime {
        Some(dir) => dir,
        None => crate::coverage::ensure_runtime(version, cfg.lt_module)?,
    };
    let [token, pos, chunk] = MODELS.map(|(jar, model)| model_package(&runtime.join(jar), model));
    let started = std::time::Instant::now();
    let bytes = rlt_chunk::build::build_artifact(&token?, &pos?, &chunk?)?;
    let out = format!("{}/chunker.rkyv", cfg.resource_dir());
    std::fs::create_dir_all(cfg.resource_dir())?;
    std::fs::write(&out, &bytes).with_context(|| format!("writing {out}"))?;
    // Load it back, so a broken artifact fails here and not in the engine.
    rlt_chunk::EnglishChunker::from_bytes(&bytes).context("loading the artifact just built")?;
    println!(
        "wrote {out}: {} bytes in {:.1}s",
        bytes.len(),
        started.elapsed().as_secs_f64()
    );
    Ok(())
}
