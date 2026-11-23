//! A desktop editor that checks its text with `rusty-lang-tool`, in xilem.
//!
//! The native counterpart of the web demo's Monaco page: a language picker, load progress, an
//! editor, and a findings panel whose buttons apply a suggestion or every first suggestion at once.
//! Loads and checks run on tokio's blocking pool behind a xilem `worker`, so the window never
//! waits on them; a check starts once typing pauses, and a result for text that has since changed
//! is dropped.
//!
//! ```text
//! cargo run --release -- --resources ../../resources          # a tree built by `cargo xtask build-lang`
//! cargo run --release -- --manifest web-artifacts.json --source artifacts/ --source https://mirror/rlt/
//! ```
//!
//! Without arguments it uses the repository's `resources/`, or the web demo's staged artifacts.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rusty_lang_tool::{
    ArtifactSource, CheckResult, Checker, Diagnostic, DiagnosticSource, ErrorKind, LoadOptions,
    Progress, TextEdit, apply_edits, plan_fixes,
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use xilem::core::fork;
use xilem::masonry::properties::Padding;
use xilem::masonry::properties::types::{AsUnit, CrossAxisAlignment};
use xilem::style::Style as _;
use xilem::view::{
    FlexExt as _, flex_col, flex_row, portal, prose, sized_box, split, text_button, text_input,
    worker,
};
use xilem::{Color, EventLoop, InsertNewline, WidgetView, WindowOptions, Xilem, palette};

/// How long typing must pause before the text is checked.
const DEBOUNCE: Duration = Duration::from_millis(250);
/// Suggestion buttons shown per finding.
const MAX_CHIPS: usize = 6;
/// Language button backgrounds: the active one, and the rest.
const ACTIVE: Color = Color::from_rgb8(0x1f, 0x4a, 0x7a);
const IDLE: Color = Color::from_rgb8(0x2a, 0x2a, 0x2a);

/// A short sample per language, so a fresh window shows findings straight away.
fn sample(code: &str) -> &'static str {
    match code {
        "en" => "Your going to recieve to many msgs. I should of checked there email yesterday.",
        "de" => "Ich habe ein Apfel gegessen. Das ist nicht richtig geshrieben.",
        "fr" => "Je voudrais un caffé et du suchre pour le petit déjeuner.",
        "es" => "Ayer comí una mazana muy delisiosa en el desayuno.",
        _ => "",
    }
}

/// Work for the worker.
enum Request {
    Load {
        checker: Arc<Checker>,
        code: String,
    },
    Check {
        checker: Arc<Checker>,
        generation: u64,
        text: String,
    },
}

/// What the worker reports back to the UI.
#[derive(Debug)]
enum Reply {
    Progress(Progress),
    Loaded(String),
    LoadFailed {
        code: String,
        cancelled: bool,
        retryable: bool,
        message: String,
    },
    Checked(u64, CheckResult),
    CheckFailed(u64, String),
}

enum Status {
    Loading(Option<Progress>),
    Ready,
    /// The message, and whether trying again can help (a network or host problem).
    Failed(String, bool),
}

struct App {
    checker: Arc<Checker>,
    language: String,
    text: String,
    /// Bumped on every edit; a check result for an older generation is stale.
    generation: u64,
    /// The latest result; its ranges are valid only while `result.text == text`.
    result: Option<CheckResult>,
    status: Status,
    sender: Option<UnboundedSender<Request>>,
}

impl App {
    fn send(&self, request: Request) {
        if let Some(s) = &self.sender {
            // The worker lives as long as the window; a closed channel means the app is closing.
            let _ = s.send(request);
        }
    }

    fn select(&mut self, code: &str) {
        code.clone_into(&mut self.language);
        self.status = Status::Loading(None);
        self.result = None;
        self.send(Request::Load {
            checker: self.checker.clone(),
            code: code.to_owned(),
        });
    }

    fn edited(&mut self, text: String) {
        self.text = text;
        self.generation += 1;
        // Check whenever some language is built, even while a switch to another one failed.
        if self.checker.language().is_some() {
            self.send(Request::Check {
                checker: self.checker.clone(),
                generation: self.generation,
                text: self.text.clone(),
            });
        }
    }

    /// The current result, if it still describes the editor's text.
    fn current(&self) -> Option<&CheckResult> {
        self.result.as_ref().filter(|r| r.text == self.text)
    }

    fn apply(&mut self, edits: &[TextEdit]) {
        if self.current().is_some() {
            let text = apply_edits(&self.text, edits);
            self.edited(text);
        }
    }

    fn on_reply(&mut self, reply: Reply) {
        match reply {
            Reply::Progress(p) if p.language == self.language => {
                self.status = Status::Loading(Some(p));
            }
            Reply::Loaded(code) if code == self.language => {
                self.status = Status::Ready;
                if self.text.trim().is_empty()
                    || ["en", "de", "fr", "es"]
                        .iter()
                        .any(|c| self.text == sample(c))
                {
                    sample(&code).clone_into(&mut self.text);
                }
                let text = self.text.clone();
                self.edited(text);
            }
            Reply::LoadFailed {
                code,
                cancelled: false,
                retryable,
                message,
            } if code == self.language => {
                self.status = Status::Failed(message, retryable);
                // Like the web demo: fall back to the language that still works, if there is one.
                if let Some(active) = self.checker.language() {
                    self.language = active;
                    let text = self.text.clone();
                    self.edited(text);
                }
            }
            Reply::Checked(generation, result) if generation == self.generation => {
                self.result = Some(result);
            }
            Reply::CheckFailed(generation, message) if generation == self.generation => {
                self.status = Status::Failed(message, false);
            }
            // Progress or results for a language or text that is no longer current.
            _ => {}
        }
    }
}

/// The worker: loads at once, checks once typing pauses, both on the blocking pool.
async fn serve(proxy: xilem::core::MessageProxy<Reply>, mut rx: UnboundedReceiver<Request>) {
    let mut pending: Option<(Arc<Checker>, u64, String)> = None;
    loop {
        let next = if pending.is_some() {
            tokio::time::timeout(DEBOUNCE, rx.recv()).await.ok()
        } else {
            Some(rx.recv().await)
        };
        match next {
            // Typing paused: check the latest text.
            None => {
                if let Some((checker, generation, text)) = pending.take() {
                    let proxy = proxy.clone();
                    tokio::task::spawn_blocking(move || {
                        let reply = match checker.check(&text) {
                            Ok(r) => Reply::Checked(generation, r),
                            Err(e) => Reply::CheckFailed(generation, e.to_string()),
                        };
                        drop(proxy.message(reply));
                    });
                }
            }
            Some(None) => break,
            Some(Some(Request::Check {
                checker,
                generation,
                text,
            })) => pending = Some((checker, generation, text)),
            Some(Some(Request::Load { checker, code })) => {
                let proxy = proxy.clone();
                tokio::task::spawn_blocking(move || {
                    let progress_proxy = std::sync::Mutex::new(proxy.clone());
                    let progress = move |p: Progress| {
                        if let Ok(px) = progress_proxy.lock() {
                            drop(px.message(Reply::Progress(p)));
                        }
                    };
                    let opts = LoadOptions {
                        on_progress: Some(&progress),
                        ..LoadOptions::default()
                    };
                    let reply = match checker.load_with(&code, &opts) {
                        Ok(()) => Reply::Loaded(code),
                        Err(e) => Reply::LoadFailed {
                            code,
                            cancelled: e.kind() == ErrorKind::Cancelled,
                            retryable: e.is_retryable(),
                            message: e.to_string(),
                        },
                    };
                    drop(proxy.message(reply));
                });
            }
        }
    }
}

fn source_label(source: DiagnosticSource) -> (&'static str, Color) {
    match source {
        DiagnosticSource::Spelling => ("spelling", Color::from_rgb8(0xf1, 0x4c, 0x4c)),
        DiagnosticSource::Grammar => ("grammar", Color::from_rgb8(0x3b, 0x9e, 0xff)),
        DiagnosticSource::Statistical => ("confusion", Color::from_rgb8(0xc5, 0x86, 0xc0)),
        DiagnosticSource::Neural => ("neural", Color::from_rgb8(0x4e, 0xc9, 0xb0)),
    }
}

/// The flagged text with a little context around it: `…going to «recieve» to many…`.
fn context(text: &str, range: &Range<usize>) -> String {
    const AROUND: usize = 24;
    let before: String = {
        let mut cs: Vec<char> = text[..range.start].chars().rev().take(AROUND).collect();
        cs.reverse();
        cs.into_iter().collect()
    };
    let after: String = text[range.end..].chars().take(AROUND).collect();
    let lead = if before.len() < range.start {
        "…"
    } else {
        ""
    };
    let trail = if range.end + after.len() < text.len() {
        "…"
    } else {
        ""
    };
    format!("{lead}{before}«{}»{after}{trail}", &text[range.clone()])
}

fn finding(text: &str, d: &Diagnostic) -> impl WidgetView<App> + use<> {
    let (label, color) = source_label(d.source);
    let chips: Vec<_> = d
        .suggestions
        .iter()
        .take(MAX_CHIPS)
        .map(|s| {
            let edit = TextEdit {
                range: d.range.clone(),
                text: s.clone(),
            };
            text_button(s.clone(), move |app: &mut App| {
                app.apply(std::slice::from_ref(&edit));
            })
        })
        .collect();
    flex_col((
        prose(format!("{label} · {}", d.code))
            .text_size(12.0)
            .text_color(color),
        prose(context(text, &d.range)),
        prose(d.message.clone()).text_size(13.0),
        flex_row(chips).gap(6.px()),
    ))
    .gap(4.px())
    .padding(8.0)
    .border_color(Color::from_rgb8(0x3a, 0x3a, 0x3a))
    .corner_radius(6.0)
}

fn mb(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss, reason = "a size label")]
    let mb = bytes as f64 / 1e6;
    format!("{mb:.1} MB")
}

fn view(app: &mut App) -> impl WidgetView<App> + use<> {
    let picker: Vec<_> = app
        .checker
        .languages()
        .iter()
        .map(|l| {
            let code = l.code.clone();
            // The active language is marked by its background, not a glyph the UI font may lack.
            let background = if l.code == app.language { ACTIVE } else { IDLE };
            text_button(
                format!("{} {}", l.label, mb(l.total_bytes)),
                move |app: &mut App| {
                    app.select(&code);
                },
            )
            .background_color(background)
        })
        .collect();

    let (status, color, retry) = match &app.status {
        Status::Loading(None) => ("Loading…".to_owned(), palette::css::LIGHT_GRAY, false),
        Status::Loading(Some(p)) => (
            format!(
                "Loading {}: {} of {}",
                p.language,
                mb(p.loaded),
                mb(p.total)
            ),
            palette::css::LIGHT_GRAY,
            false,
        ),
        Status::Ready => {
            let n = app.current().map_or(0, |r| r.diagnostics.len());
            (
                format!("{n} {}", if n == 1 { "issue" } else { "issues" }),
                palette::css::LIGHT_GRAY,
                false,
            )
        }
        Status::Failed(m, retryable) => (format!("⚠ {m}"), palette::css::ORANGE_RED, *retryable),
    };
    let language = app.language.clone();
    // The message takes the row's free width and wraps, so a long error cannot push the Retry
    // button off the window or widen the layout.
    let status_line = flex_row((
        prose(status).text_color(color).flex(1.0),
        retry.then(|| text_button("Retry", move |app: &mut App| app.select(&language))),
    ))
    .gap(8.px());

    let editor = text_input(app.text.clone(), |app: &mut App, text| app.edited(text))
        .insert_newline(InsertNewline::OnEnter)
        .placeholder("Type or paste text to check");

    let findings: Vec<_> = app.current().map_or_else(Vec::new, |r| {
        r.diagnostics.iter().map(|d| finding(&r.text, d)).collect()
    });
    let fixable = app
        .current()
        .map_or(0, |r| plan_fixes(&r.diagnostics).len());
    let fix_all = (fixable > 1).then(|| {
        text_button(format!("Fix all ({fixable})"), |app: &mut App| {
            let plan = app
                .current()
                .map_or_else(Vec::new, |r| plan_fixes(&r.diagnostics));
            app.apply(&plan);
        })
    });
    // Fill: findings take the panel's width, so their text wraps instead of running off the edge.
    let panel = portal(
        flex_col((
            fix_all,
            flex_col(findings)
                .gap(8.px())
                .cross_axis_alignment(CrossAxisAlignment::Fill),
        ))
        .gap(8.px())
        .cross_axis_alignment(CrossAxisAlignment::Fill)
        // The portal draws its scrollbar over the content; keep the right edge clear of it.
        .padding(Padding {
            top: 8.0,
            bottom: 8.0,
            left: 8.0,
            right: 8.0 + xilem::masonry::theme::SCROLLBAR_WIDTH + 4.0,
        }),
    );

    fork(
        flex_col((
            prose("rusty-lang-tool · LanguageTool's rules, checked natively").text_size(18.0),
            flex_row(picker).gap(6.px()),
            status_line,
            split(sized_box(editor).expand(), panel)
                .split_point(0.6)
                .flex(1.0),
        ))
        .gap(10.px())
        .cross_axis_alignment(CrossAxisAlignment::Fill)
        .must_fill_major_axis(true)
        .padding(16.0),
        worker(
            serve,
            |app: &mut App, sender| {
                app.sender = Some(sender);
                let code = app.language.clone();
                app.select(&code);
            },
            App::on_reply,
        ),
    )
}

/// `--resources DIR`, or `--manifest FILE --source DIR|URL…`, or the repository's own artifacts.
fn open_checker(args: &[String]) -> Result<Checker, String> {
    let value = |flag: &str| args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone());
    if let Some(dir) = value("--resources") {
        return Checker::from_resources(dir).map_err(|e| e.to_string());
    }
    if let Some(manifest) = value("--manifest") {
        let sources: Result<Vec<ArtifactSource>, String> = args
            .windows(2)
            .filter(|w| w[0] == "--source")
            .map(|w| {
                if w[1].starts_with("http://") || w[1].starts_with("https://") {
                    ArtifactSource::url(w[1].clone()).map_err(|e| e.to_string())
                } else {
                    Ok(ArtifactSource::Dir(PathBuf::from(&w[1])))
                }
            })
            .collect();
        return sources?
            .into_iter()
            .fold(
                Checker::builder().manifest_path(manifest),
                rusty_lang_tool::CheckerBuilder::source,
            )
            .build()
            .map_err(|e| e.to_string());
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    Checker::from_resources(repo.join("resources")).or_else(|_| {
        let web = repo.join("web/static");
        Checker::builder()
            .manifest_path(web.join("web-artifacts.json"))
            .source(ArtifactSource::Dir(web.join("artifacts")))
            .build()
            .map_err(|e| e.to_string())
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    let args: Vec<String> = std::env::args().collect();
    let checker = open_checker(&args)?;
    let language = checker
        .languages()
        .iter()
        .find(|l| l.code == "en")
        .or_else(|| checker.languages().first())
        .map(|l| l.code.clone())
        .ok_or("no language available")?;
    let app = App {
        checker: Arc::new(checker),
        language,
        text: String::new(),
        generation: 0,
        result: None,
        status: Status::Loading(None),
        sender: None,
    };
    // Wide enough for the language row (seven languages) and the findings panel beside the editor.
    let window = WindowOptions::new("rusty-lang-tool")
        .with_initial_inner_size(xilem::dpi::LogicalSize::new(1200.0, 780.0))
        .with_min_inner_size(xilem::dpi::LogicalSize::new(1000.0, 520.0));
    Xilem::new_simple(app, view, window).run_in(EventLoop::with_user_event())?;
    Ok(())
}
