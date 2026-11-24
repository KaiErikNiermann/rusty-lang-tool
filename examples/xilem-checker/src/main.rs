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
use xilem::masonry::properties::types::{AsUnit, CrossAxisAlignment, MainAxisAlignment};
use xilem::style::Style as _;
use xilem::view::{
    FlexExt as _, button, flex_col, flex_row, label, portal, progress_bar, prose, sized_box, split,
    text_input, worker,
};
use xilem::{Color, EventLoop, FontWeight, InsertNewline, WidgetView, WindowOptions, Xilem};

mod theme;

/// How long typing must pause before the text is checked.
const DEBOUNCE: Duration = Duration::from_millis(250);
/// Suggestion buttons shown per finding.
const MAX_CHIPS: usize = 6;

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
        DiagnosticSource::Spelling => ("Spelling", theme::SPELLING),
        DiagnosticSource::Grammar => ("Grammar", theme::GRAMMAR),
        DiagnosticSource::Statistical => ("Confusion", theme::CONFUSION),
        DiagnosticSource::Neural => ("Neural", theme::NEURAL),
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

/// A suggestion: a quiet chip in the accent colour, left-aligned under its finding.
fn chip(text: String, edit: TextEdit) -> impl WidgetView<App> + use<> {
    button(
        label(text)
            .text_size(theme::TEXT_BODY)
            .weight(FontWeight::MEDIUM)
            .color(theme::ACCENT),
        move |app: &mut App| app.apply(std::slice::from_ref(&edit)),
    )
    .background_color(theme::ACCENT_SOFT)
    .active_background_color(theme::ACCENT_SOFT_PRESSED)
    .border_color(theme::ACCENT_SOFT)
    .hovered_border_color(theme::ACCENT)
    .padding(Padding::from_vh(4., 10.))
}

/// The one primary action on screen: filled with the accent.
fn primary<F>(text: String, on_press: F) -> impl WidgetView<App> + use<F>
where
    F: Fn(&mut App) + Send + Sync + 'static,
{
    button(
        label(text)
            .text_size(theme::TEXT_BODY)
            .weight(FontWeight::SEMI_BOLD)
            .color(theme::ON_ACCENT),
        on_press,
    )
    .background_color(theme::ACCENT)
    .active_background_color(theme::ACCENT_PRESSED)
    .border_color(theme::ACCENT)
    .hovered_border_color(theme::INK)
}

/// A small round swatch in a category's colour, beside its name.
fn dot(color: Color) -> impl WidgetView<App> + use<> {
    sized_box(label(""))
        .width(8.px())
        .height(8.px())
        .background_color(color)
        .corner_radius(4.0)
}

fn finding(text: &str, d: &Diagnostic) -> impl WidgetView<App> + use<> {
    let (category, color) = source_label(d.source);
    let chips: Vec<_> = d
        .suggestions
        .iter()
        .take(MAX_CHIPS)
        .map(|s| {
            chip(
                s.clone(),
                TextEdit {
                    range: d.range.clone(),
                    text: s.clone(),
                },
            )
        })
        .collect();
    flex_col((
        // Category in its colour with a swatch, the rule id beside it in monospace.
        flex_row((
            dot(color),
            label(category)
                .text_size(theme::TEXT_SMALL)
                .weight(FontWeight::SEMI_BOLD)
                .color(color),
            label(d.code.clone())
                .text_size(theme::TEXT_SMALL)
                .font("monospace")
                .color(theme::INK_DIM),
        ))
        .gap(6.px()),
        prose(context(text, &d.range)).text_size(theme::TEXT_BODY),
        prose(d.message.clone())
            .text_size(theme::TEXT_SMALL)
            .text_color(theme::INK_DIM),
        flex_row(chips)
            .gap(6.px())
            .main_axis_alignment(MainAxisAlignment::Start),
    ))
    .gap(6.px())
    .cross_axis_alignment(CrossAxisAlignment::Fill)
    .padding(Padding::from_vh(10., 12.))
    .background_color(theme::CARD)
    .corner_radius(theme::RADIUS_CONTROL)
}

fn mb(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss, reason = "a size label")]
    let mb = bytes as f64 / 1e6;
    format!("{mb:.1} MB")
}

/// One language in the segmented picker: the name, and its download size dimmed beside it. The
/// selected one takes the soft accent, an accent edge and full ink; the rest sit flat and dimmed.
fn segment(name: &str, size: String, selected: bool, code: String) -> impl WidgetView<App> + use<> {
    let (ink, background, edge) = if selected {
        (theme::INK, theme::ACCENT_SOFT, theme::ACCENT)
    } else {
        (theme::INK_DIM, theme::RAISED, theme::RAISED)
    };
    button(
        flex_row((
            label(name.to_owned())
                .text_size(theme::TEXT_BODY)
                // One weight for every state: a bolder selected label would change its width and
                // shift the whole row on every switch.
                .weight(FontWeight::MEDIUM)
                .color(ink),
            label(size)
                .text_size(theme::TEXT_SMALL)
                .color(theme::INK_DIM),
        ))
        .gap(6.px()),
        move |app: &mut App| app.select(&code),
    )
    .background_color(background)
    .active_background_color(theme::PRESSED)
    .border_color(edge)
    .hovered_border_color(if selected {
        theme::ACCENT
    } else {
        theme::EDGE_HOVER
    })
    .padding(Padding::from_vh(5., 12.))
}

/// A language's name for a code ("German" for `de`), or the code when it is not in the manifest.
fn language_label(app: &App, code: &str) -> String {
    app.checker
        .languages()
        .iter()
        .find(|l| l.code == code)
        .map_or_else(|| code.to_owned(), |l| l.label.clone())
}

/// The title, and the load progress at the row's end.
fn header(app: &App) -> impl WidgetView<App> + use<> {
    // The status at the header's end: a progress bar while loading. The issue count is on the
    // findings panel, so it is not repeated here.
    let (status, progress) = match &app.status {
        Status::Loading(None) => ("Loading…".to_owned(), Some(None)),
        Status::Loading(Some(p)) => {
            #[allow(clippy::cast_precision_loss, reason = "a progress fraction")]
            let fraction = p.loaded as f64 / p.total.max(1) as f64;
            (
                format!(
                    "Loading {}: {} of {}",
                    language_label(app, &p.language),
                    mb(p.loaded),
                    mb(p.total)
                ),
                Some(Some(fraction)),
            )
        }
        Status::Ready | Status::Failed(..) => (String::new(), None),
    };
    flex_row((
        flex_col((
            label("rusty-lang-tool")
                .text_size(theme::TEXT_TITLE)
                .weight(FontWeight::SEMI_BOLD),
            label("LanguageTool's rules, checked natively")
                .text_size(theme::TEXT_SMALL)
                .color(theme::INK_DIM),
        ))
        .gap(2.px())
        .cross_axis_alignment(CrossAxisAlignment::Start),
        flex_row((
            // At its own height: the bar prints its percentage inside itself.
            progress.map(|f| sized_box(progress_bar(f)).width(160.px())),
            label(status)
                .text_size(theme::TEXT_BODY)
                .color(theme::INK_DIM),
        ))
        .gap(10.px()),
    ))
    .main_axis_alignment(MainAxisAlignment::SpaceBetween)
}

/// A failure's message on a tinted banner, with Retry when a retry can help.
fn banner(app: &App) -> Option<impl WidgetView<App> + use<>> {
    match &app.status {
        Status::Failed(message, retryable) => {
            let language = app.language.clone();
            Some(
                flex_row((
                    prose(message.clone())
                        .text_size(theme::TEXT_BODY)
                        .text_color(theme::DANGER)
                        .flex(1.0),
                    retryable.then(|| {
                        button(
                            label("Retry")
                                .text_size(theme::TEXT_BODY)
                                .color(theme::DANGER),
                            move |app: &mut App| app.select(&language),
                        )
                        .background_color(theme::DANGER_SOFT)
                        .border_color(theme::DANGER)
                    }),
                ))
                .gap(10.px())
                .padding(Padding::from_vh(8., 12.))
                .background_color(theme::DANGER_SOFT)
                .corner_radius(theme::RADIUS_CONTROL),
            )
        }
        _ => None,
    }
}

/// The findings: a header with the count and Fix all, then a card per finding.
fn findings_panel(app: &App) -> impl WidgetView<App> + use<> {
    let findings: Vec<_> = app.current().map_or_else(Vec::new, |r| {
        r.diagnostics.iter().map(|d| finding(&r.text, d)).collect()
    });
    let count = findings.len();
    let fixable = app
        .current()
        .map_or(0, |r| plan_fixes(&r.diagnostics).len());
    let fix_all = (fixable > 1).then(|| {
        primary(format!("Fix all ({fixable})"), |app: &mut App| {
            let plan = app
                .current()
                .map_or_else(Vec::new, |r| plan_fixes(&r.diagnostics));
            app.apply(&plan);
        })
    });
    let panel_header = flex_row((
        flex_row((
            label("ISSUES")
                .text_size(11.0)
                .weight(FontWeight::SEMI_BOLD)
                .color(theme::INK_DIM),
            label(count.to_string())
                .text_size(theme::TEXT_SMALL)
                .color(theme::INK_DIM),
        ))
        .gap(6.px()),
        fix_all,
    ))
    .main_axis_alignment(MainAxisAlignment::SpaceBetween)
    .padding(Padding::from_vh(10., 12.));
    // Fill: findings take the panel's width, so their text wraps instead of running off the edge.
    let list = portal(
        flex_col(findings)
            .gap(8.px())
            .cross_axis_alignment(CrossAxisAlignment::Fill)
            // The portal draws its scrollbar over the content; keep the right edge clear of it.
            .padding(Padding {
                top: 0.0,
                bottom: 12.0,
                left: 12.0,
                right: 12.0 + xilem::masonry::theme::SCROLLBAR_WIDTH + 4.0,
            }),
    );
    flex_col((panel_header, list.flex(1.0)))
        .cross_axis_alignment(CrossAxisAlignment::Fill)
        .must_fill_major_axis(true)
        .background_color(theme::RAISED)
        .border_color(theme::EDGE)
        .border_width(1.0)
        .corner_radius(theme::RADIUS_PANEL)
}

fn view(app: &mut App) -> impl WidgetView<App> + use<> {
    let picker: Vec<_> = app
        .checker
        .languages()
        .iter()
        .map(|l| {
            segment(
                &l.label,
                mb(l.total_bytes),
                l.code == app.language,
                l.code.clone(),
            )
        })
        .collect();
    let picker = flex_row(picker)
        .gap(2.px())
        .padding(3.0)
        .background_color(theme::RAISED)
        .border_color(theme::EDGE)
        .border_width(1.0)
        .corner_radius(theme::RADIUS_PANEL);

    let editor = text_input(app.text.clone(), |app: &mut App, text| app.edited(text))
        .insert_newline(InsertNewline::OnEnter)
        .placeholder("Type or paste text to check");

    let header = header(app);
    let banner = banner(app);
    let panel = findings_panel(app);
    fork(
        flex_col((
            header,
            flex_row((picker,)).main_axis_alignment(MainAxisAlignment::Start),
            banner,
            split(sized_box(editor).expand(), panel)
                .split_point(0.58)
                // One thin line as the drag handle, with a wider area to grab (masonry colours it).
                .bar_size(2.px())
                .min_bar_area(12.px())
                .solid_bar(true)
                .flex(1.0),
        ))
        .gap(12.px())
        .cross_axis_alignment(CrossAxisAlignment::Fill)
        .must_fill_major_axis(true)
        .padding(Padding::from_vh(14., 16.))
        .background_color(theme::SURFACE),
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
    Xilem::new_simple(app, view, window)
        .with_default_properties(theme::defaults())
        .run_in(EventLoop::with_user_event())?;
    Ok(())
}
