//! The AI tab: the provider and model of the configuration, translating the missing keys, and
//! reviewing the translations with suggestions to accept, edit or reject. Requests run on a
//! thread of their own and can be cancelled at any time; the window stays responsive.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FontWeight, Role, SharedString, Subscription, Task, Window, div, prelude::*, px,
    relative, rems,
};
use translify_ai::review::{DEFAULT_MIN_SCORE, ReviewOptions};
use translify_ai::{HttpChat, TranslateOptions};

use crate::input::{self, TextField};
use crate::jobs::{self, Decision, Proposal, Provider, ReviewState, TranslateState};
use crate::project::Notice;
use crate::theme::{Theme, size};
use crate::ui::{self, badge, button, chip, icon};
use crate::workspace::{Workspace, plural};

/// How often a run's progress is shown.
const POLL: Duration = Duration::from_millis(150);

enum Run {
    Translate { state: Arc<Mutex<TranslateState>>, cancel: Arc<AtomicBool> },
    Review { state: Arc<Mutex<ReviewState>>, cancel: Arc<AtomicBool> },
}

impl Run {
    fn cancel(&self) {
        match self {
            Run::Translate { cancel, .. } | Run::Review { cancel, .. } => cancel.store(true, Ordering::Relaxed),
        }
    }

    fn cancelling(&self) -> bool {
        match self {
            Run::Translate { cancel, .. } | Run::Review { cancel, .. } => cancel.load(Ordering::Relaxed),
        }
    }
}

pub struct AiView {
    workspace: Entity<Workspace>,
    generation: u64,
    provider: Provider,
    /// The languages besides the default one, with their keys to translate.
    languages: Vec<(String, usize)>,
    /// Why a language's keys could not be counted: a file without a source that can be told.
    unpaired: Option<String>,
    translate: BTreeSet<String>,
    review: BTreeSet<String>,
    min_score: Entity<TextField>,
    run: Option<Run>,
    /// The last run's progress, kept to be shown once it ends.
    translated: Option<TranslateState>,
    reviewed: Option<ReviewState>,
    proposals: Vec<Proposal>,
    editing: Option<usize>,
    suggestion: Entity<TextField>,
    _poll: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Notice> for AiView {}

impl AiView {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> AiView {
        let min_score = cx.new(|cx| TextField::new("Minimum score", "80", cx).with_text(DEFAULT_MIN_SCORE.to_string()));
        let suggestion = cx.new(|cx| TextField::new("Suggested translation", "", cx));
        let subscriptions = vec![
            cx.observe(&workspace, |view: &mut AiView, _, cx| view.rebuild(cx)),
            cx.subscribe_in(&suggestion, window, |view: &mut AiView, field, _: &input::Submitted, _, cx| {
                if let Some(index) = view.editing.take() {
                    view.proposals[index].suggested = field.read(cx).content.clone();
                    view.proposals[index].decision = Decision::Accepted;
                    cx.notify();
                }
            }),
            cx.subscribe(&suggestion, |view: &mut AiView, _, _: &input::Cancelled, cx| {
                view.editing = None;
                cx.notify();
            }),
        ];
        let provider = Provider::of(&workspace.read(cx).root, &workspace.read(cx).config.ai);
        let mut view = AiView {
            workspace,
            generation: 0,
            provider,
            languages: Vec::new(),
            unpaired: None,
            translate: BTreeSet::new(),
            review: BTreeSet::new(),
            min_score,
            run: None,
            translated: None,
            reviewed: None,
            proposals: Vec::new(),
            editing: None,
            suggestion,
            _poll: None,
            _subscriptions: subscriptions,
        };
        view.rebuild(cx);
        view
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        if workspace.generation == self.generation {
            return;
        }
        self.generation = workspace.generation;
        self.provider = Provider::of(&workspace.root, &workspace.config.ai);
        let default_language = workspace.default_language().to_owned();
        let others: Vec<String> = workspace.languages.iter().filter(|language| **language != default_language).cloned().collect();
        self.unpaired = None;
        self.languages = others
            .iter()
            .map(|language| {
                // One language at a time: a file without source leaves the others' counts right.
                let count = match jobs::translate_jobs(&workspace.files, &default_language, std::slice::from_ref(language)) {
                    Ok(jobs) => jobs.iter().map(|job| job.entries.len()).sum(),
                    Err(error) => {
                        self.unpaired.get_or_insert_with(|| error.to_string());
                        0
                    }
                };
                (language.clone(), count)
            })
            .collect();
        let first = self.translate.is_empty() && self.review.is_empty();
        self.translate.retain(|language| others.contains(language));
        self.review.retain(|language| others.contains(language));
        if first {
            self.translate = others.iter().cloned().collect();
            self.review = others.iter().cloned().collect();
        }
        cx.notify();
    }

    fn running(&self) -> bool {
        self.run.is_some()
    }

    fn check_key(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        self.provider = Provider::of(&workspace.root, &workspace.config.ai);
        let text = match &self.provider.variable {
            None => format!("{} is used without an API key: AI is ready.", self.provider.name),
            Some(variable) if self.provider.ready => format!("{variable} is set: AI is ready."),
            Some(variable) => format!("{variable} is still not set."),
        };
        cx.emit(if self.provider.ready { Notice::info(text) } else { Notice::error(text) });
        cx.notify();
    }

    /// A client of the configured provider, or a notice naming the missing variable.
    fn chat(&mut self, cx: &mut Context<Self>) -> Option<HttpChat> {
        let workspace = self.workspace.read(cx);
        match HttpChat::from_config(&workspace.root, &workspace.config.ai) {
            Ok(chat) => Some(chat),
            Err(error) => {
                cx.emit(Notice::error(error.to_string()));
                None
            }
        }
    }

    fn start_translate(&mut self, cx: &mut Context<Self>) {
        if self.running() {
            return;
        }
        let Some(chat) = self.chat(cx) else { return };
        let workspace = self.workspace.read(cx);
        let default_language = workspace.default_language().to_owned();
        let languages: Vec<String> = self.translate.iter().cloned().collect();
        let jobs = match jobs::translate_jobs(&workspace.files, &default_language, &languages) {
            Ok(jobs) => jobs,
            Err(error) => {
                cx.emit(Notice::error(format!("{error}.")));
                return;
            }
        };
        if jobs.is_empty() {
            cx.emit(Notice::info("Nothing to translate: every key of these languages has a translation."));
            return;
        }
        let options = TranslateOptions::from_config(&workspace.config.ai, &default_language);
        let root = workspace.root.clone();
        let state = Arc::new(Mutex::new(TranslateState::default()));
        let mut checkpoint = jobs::checkpoint(&root, &workspace.config, &workspace.files, &languages, &state);
        let cancel = Arc::new(AtomicBool::new(false));
        let chat = jobs::connect(chat, &cancel, &state);
        let (thread_state, thread_cancel) = (state.clone(), cancel.clone());
        std::thread::spawn(move || jobs::translate(&root, &chat, &options, &jobs, &mut checkpoint, &thread_cancel, &thread_state));
        self.translated = None;
        self.run = Some(Run::Translate { state, cancel });
        self.poll_soon(cx);
    }

    fn start_review(&mut self, cx: &mut Context<Self>) {
        if self.running() {
            return;
        }
        let min_score = match self.min_score.read(cx).content.trim().parse::<u8>() {
            Ok(score) if score <= 100 => score,
            _ => {
                cx.emit(Notice::error("The minimum score is a number from 0 to 100."));
                return;
            }
        };
        if self.review.is_empty() {
            cx.emit(Notice::error("Choose at least one language to review."));
            return;
        }
        let Some(chat) = self.chat(cx) else { return };
        let workspace = self.workspace.read(cx);
        let mut options = ReviewOptions::from_config(&workspace.config.ai, workspace.default_language());
        options.languages = self.review.iter().cloned().collect();
        options.min_score = min_score;
        let (root, files) = (workspace.root.clone(), workspace.files.clone());
        let state = Arc::new(Mutex::new(ReviewState::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let chat = jobs::connect(chat, &cancel, &state);
        let (thread_state, thread_cancel) = (state.clone(), cancel.clone());
        std::thread::spawn(move || jobs::review(&root, &chat, &options, &files, &thread_cancel, &thread_state));
        self.reviewed = None;
        self.proposals.clear();
        self.editing = None;
        self.run = Some(Run::Review { state, cancel });
        self.poll_soon(cx);
    }

    /// Shows the run's progress until it ends.
    fn poll_soon(&mut self, cx: &mut Context<Self>) {
        self._poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let running = this.update(cx, |view, cx| view.poll(cx)).unwrap_or(false);
                if !running {
                    break;
                }
            }
        }));
        cx.notify();
    }

    /// Takes the run's progress; false once it ended.
    fn poll(&mut self, cx: &mut Context<Self>) -> bool {
        cx.notify();
        match &self.run {
            Some(Run::Translate { state, .. }) => {
                let state = state.lock().map(|state| state.clone()).unwrap_or_default();
                let Some(finished) = state.finished.clone() else {
                    self.translated = Some(state);
                    return true;
                };
                self.run = None;
                let written = state.written.len();
                let mut text = match finished {
                    Ok(keys) => format!(
                        "Translated {} with {} and wrote {}.",
                        plural(keys, "key", "keys"),
                        self.provider.model,
                        plural(written, "file", "files")
                    ),
                    Err(error) => format!(
                        "The translation stopped: {error} {} written before. The finished batches are saved: translate the same languages again to go on after them.",
                        plural(written, "file was", "files were")
                    ),
                };
                for warning in &state.warnings {
                    text.push('\n');
                    text.push_str(warning);
                }
                let failed = state.finished.as_ref().is_some_and(Result::is_err);
                self.translated = Some(state);
                cx.emit(if failed { Notice::error(text) } else { Notice::info(text) });
                self.workspace.update(cx, |workspace, cx| {
                    workspace.reload();
                    cx.notify();
                });
                false
            }
            Some(Run::Review { state, .. }) => {
                let state = state.lock().map(|state| state.clone()).unwrap_or_default();
                let Some(finished) = state.finished.clone() else {
                    self.reviewed = Some(state);
                    return true;
                };
                self.run = None;
                let failed = finished.is_err();
                let mut text = match finished {
                    Ok(report) => {
                        self.proposals = jobs::proposals(&report);
                        let reviewed: usize = report.languages.iter().map(|language| language.reviewed).sum();
                        let below: usize = report.languages.iter().map(|language| language.items.len()).sum();
                        format!(
                            "Reviewed {}: {} below {}, {}.",
                            plural(reviewed, "translation", "translations"),
                            below,
                            report.min_score,
                            plural(self.proposals.len(), "suggestion", "suggestions")
                        )
                    }
                    Err(error) => format!("The review stopped: {error} The verdicts received are kept for next time."),
                };
                for warning in &state.warnings {
                    text.push('\n');
                    text.push_str(warning);
                }
                cx.emit(if failed || !state.warnings.is_empty() { Notice::error(text) } else { Notice::info(text) });
                self.reviewed = Some(state);
                // The review cache changed: the low scores of Translations follow.
                self.workspace.update(cx, |workspace, cx| {
                    workspace.reload();
                    cx.notify();
                });
                false
            }
            None => false,
        }
    }

    fn decide(&mut self, index: usize, decision: Decision, cx: &mut Context<Self>) {
        if let Some(proposal) = self.proposals.get_mut(index) {
            proposal.decision = decision;
        }
        if self.editing == Some(index) {
            self.editing = None;
        }
        cx.notify();
    }

    fn decide_all(&mut self, decision: Decision, cx: &mut Context<Self>) {
        for proposal in &mut self.proposals {
            proposal.decision = decision;
        }
        self.editing = None;
        cx.notify();
    }

    fn edit(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.proposals[index].suggested.clone();
        self.suggestion.update(cx, |field, cx| field.set_text(text, cx));
        self.editing = Some(index);
        window.focus(&gpui::Focusable::focus_handle(self.suggestion.read(cx), cx), cx);
        cx.notify();
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        if let Some(index) = self.editing.take() {
            self.proposals[index].suggested = self.suggestion.read(cx).content.clone();
        }
        let accepted = self.proposals.iter().filter(|proposal| proposal.decision == Decision::Accepted).count();
        let workspace = self.workspace.read(cx);
        let result = jobs::apply_plan(&workspace.files, &self.proposals).and_then(|plan| {
            plan.apply()?;
            Ok(plan.writes.len())
        });
        match result {
            Ok(files) => {
                self.proposals.retain(|proposal| proposal.decision != Decision::Accepted);
                cx.emit(Notice::info(format!(
                    "Updated {} in {}.",
                    plural(accepted, "translation", "translations"),
                    plural(files, "file", "files")
                )));
                self.workspace.update(cx, |workspace, cx| {
                    workspace.reload();
                    cx.notify();
                });
            }
            Err(error) => cx.emit(Notice::error(format!("{error:#}"))),
        }
        cx.notify();
    }

    fn provider_card(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let provider = &self.provider;
        let key = if provider.ready {
            let text = provider.variable.as_ref().map_or_else(|| "No API key is used".to_owned(), |variable| format!("{variable} is set"));
            badge(theme.success, "check", text).into_any_element()
        } else {
            div()
                .id("missing-key")
                .role(Role::Alert)
                .flex()
                .items_start()
                .gap(rems(0.5))
                .p(rems(0.65))
                .rounded(px(8.))
                .bg(theme.danger.bg)
                .text_color(theme.danger.fg)
                .text_size(rems(size::BODY))
                .child(icon("alert", 1., theme.danger.fg))
                .child(div().flex_1().min_w(px(0.)).child(format!(
                    "The {} API key is missing: set the environment variable {} in the shell that starts Translify, or in the project's .env file, then check again.",
                    provider.name,
                    provider.variable.as_deref().unwrap_or_default()
                )))
                .into_any_element()
        };
        ui::card(cx)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.6))
                    .child(icon("sparkles", 1.2, theme.accent_text))
                    .child(ui::heading("Provider", 2, cx))
                    .child(div().flex_1())
                    .child(
                        button("check-key", "Check again")
                            .icon("refresh")
                            .description("Read the API key again")
                            .on_click(cx.listener(|view, _, _, cx| view.check_key(cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(rems(1.5))
                    .child(field("Provider", provider.name.clone(), cx))
                    .child(field("Model", provider.model.clone(), cx))
                    .child(field("API key variable", provider.variable.clone().unwrap_or_else(|| "none".to_owned()), cx)),
            )
            .child(key)
            .child(ui::small("The provider and model are the ai settings of .translify/config.yml: change them in Settings.", cx))
    }

    fn translate_card(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let total: usize = self.languages.iter().filter(|(language, _)| self.translate.contains(language)).map(|(_, count)| count).sum();
        let chips = self.languages.iter().enumerate().map(|(index, (language, count))| {
            let name = language.clone();
            chip(
                SharedString::from(format!("translate-{index}")),
                self.translate.contains(language),
                format!("{language} · {count}"),
                cx.listener(move |view, _, _, cx| {
                    if !view.translate.remove(&name) {
                        view.translate.insert(name.clone());
                    }
                    cx.notify();
                }),
                cx,
            )
        });
        let progress = match (&self.run, &self.translated) {
            (Some(Run::Translate { state, .. }), _) => state.lock().ok().map(|state| state.clone()),
            (_, Some(state)) => Some(state.clone()),
            _ => None,
        };
        let running = matches!(self.run, Some(Run::Translate { .. }));
        ui::card(cx)
            .child(div().flex().items_center().gap(rems(0.6)).child(icon("globe", 1.2, theme.accent_text)).child(ui::heading("Translate missing keys", 2, cx)))
            .child(ui::muted("Translates the keys each language lacks or leaves empty, from the default language, and writes each file as soon as it is done, keeping its formatting.", cx))
            .when(self.languages.is_empty(), |el| el.child(ui::muted("The project has only its default language: add another one first.", cx)))
            .children(self.unpaired.clone().map(|error| ui::muted(format!("{error}."), cx)))
            .child(div().flex().flex_wrap().gap(rems(0.4)).children(chips))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.5))
                    .child(
                        button("translate", format!("Translate {}", plural(total, "key", "keys")))
                            .primary()
                            .icon("play")
                            .disabled(total == 0 || self.running() || !self.provider.ready)
                            .description(if self.provider.ready { "Send the keys to the model" } else { "Set the API key first" })
                            .on_click(cx.listener(|view, _, _, cx| view.start_translate(cx))),
                    )
                    .when(running, |el| el.child(self.cancel_button("cancel-translate", cx))),
            )
            .children(progress.as_ref().and_then(|state| state.retry.clone()).map(|retry| retry_line("translate-retry", retry, theme)))
            .children(progress.map(|state| {
                div().id("translate-progress").role(Role::List).aria_label("Translation progress").flex().flex_col().gap(rems(0.35)).children(state.files.iter().map(|file| {
                    let done = state.written.contains(&file.file);
                    progress_line(theme, &file.language, &file.file, file.translated_keys, file.total_keys, done)
                }))
            }))
    }

    fn cancel_button(&self, id: &'static str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let cancelling = self.run.as_ref().is_some_and(Run::cancelling);
        button(id, if cancelling { "Cancelling…" } else { "Cancel" })
            .danger()
            .icon("close")
            .disabled(cancelling)
            .description("Stop now; what was written stays")
            .on_click(cx.listener(|view, _, _, cx| {
                if let Some(run) = &view.run {
                    run.cancel();
                }
                cx.notify();
            }))
    }

    fn review_card(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let chips = self.languages.iter().enumerate().map(|(index, (language, _))| {
            let name = language.clone();
            chip(
                SharedString::from(format!("review-{index}")),
                self.review.contains(language),
                language.clone(),
                cx.listener(move |view, _, _, cx| {
                    if !view.review.remove(&name) {
                        view.review.insert(name.clone());
                    }
                    cx.notify();
                }),
                cx,
            )
        });
        let progress = match (&self.run, &self.reviewed) {
            (Some(Run::Review { state, .. }), _) => state.lock().ok().map(|state| state.clone()),
            (_, Some(state)) => Some(state.clone()),
            _ => None,
        };
        let running = matches!(self.run, Some(Run::Review { .. }));
        ui::card(cx)
            .child(div().flex().items_center().gap(rems(0.6)).child(icon("sparkles", 1.2, theme.accent_text)).child(ui::heading("Review translations", 2, cx)))
            .child(ui::muted("The model scores each translation from 0 to 100 and suggests a better one below the minimum score. Verdicts are kept in .translify/review.json: unchanged translations are not paid for twice.", cx))
            .child(div().flex().flex_wrap().gap(rems(0.4)).children(chips))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(rems(0.5))
                    .child(div().flex().flex_col().gap(rems(0.25)).w(rems(8.)).child(ui::label("Minimum score", cx)).child(self.min_score.clone()))
                    .child(
                        button("review", "Review")
                            .primary()
                            .icon("play")
                            .disabled(self.review.is_empty() || self.running() || !self.provider.ready)
                            .description(if self.provider.ready { "Send the translations to the model" } else { "Set the API key first" })
                            .on_click(cx.listener(|view, _, _, cx| view.start_review(cx))),
                    )
                    .when(running, |el| el.child(self.cancel_button("cancel-review", cx))),
            )
            .children(progress.as_ref().and_then(|state| state.retry.clone()).map(|retry| retry_line("review-retry", retry, theme)))
            .children(progress.map(|state| {
                div().id("review-progress").role(Role::List).aria_label("Review progress").flex().flex_col().gap(rems(0.35)).children(state.languages.iter().map(|language| {
                    let note = if language.cached > 0 { format!("{} cached", language.cached) } else { String::new() };
                    progress_line(theme, &language.language, &note, language.reviewed, language.total, language.reviewed == language.total)
                }))
            }))
    }

    fn suggestions(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let accepted = self.proposals.iter().filter(|proposal| proposal.decision == Decision::Accepted).count();
        ui::card(cx)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(rems(0.5))
                    .child(ui::heading(format!("Suggestions ({})", self.proposals.len()), 2, cx))
                    .child(div().flex_1())
                    .child(
                        button("accept-all", "Accept all")
                            .icon("check")
                            .on_click(cx.listener(|view, _, _, cx| view.decide_all(Decision::Accepted, cx))),
                    )
                    .child(
                        button("reject-all", "Reject all")
                            .ghost()
                            .icon("close")
                            .on_click(cx.listener(|view, _, _, cx| view.decide_all(Decision::Rejected, cx))),
                    )
                    .child(
                        button("apply", format!("Apply {accepted}"))
                            .primary()
                            .icon("save")
                            .disabled(accepted == 0)
                            .description("Write the accepted translations, keeping each file's formatting")
                            .on_click(cx.listener(|view, _, _, cx| view.apply(cx))),
                    ),
            )
            .child(
                div()
                    .id("suggestions")
                    .role(Role::List)
                    .aria_label("Suggestions")
                    .flex()
                    .flex_col()
                    .gap(rems(0.6))
                    .children(self.proposals.iter().enumerate().map(|(index, proposal)| self.proposal(index, proposal, theme, cx))),
            )
    }

    fn proposal(&self, index: usize, proposal: &Proposal, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tone = if proposal.score < 50 { theme.danger } else { theme.warning };
        let (state_tone, state_icon, state) = match proposal.decision {
            Decision::Pending => (theme.info, "dot", "To decide"),
            Decision::Accepted => (theme.success, "check", "Accepted"),
            Decision::Rejected => (theme.danger, "close", "Rejected"),
        };
        let editing = self.editing == Some(index);
        let column = |label: &'static str, text: String, cx: &mut Context<Self>| {
            div()
                .flex()
                .flex_col()
                .gap(rems(0.2))
                .flex_1()
                .min_w(rems(10.))
                .child(ui::label(label, cx))
                .child(div().text_color(theme.text).child(text))
        };
        let suggested = if editing {
            div()
                .flex()
                .flex_col()
                .gap(rems(0.2))
                .flex_1()
                .min_w(rems(10.))
                .child(ui::label("Suggested (Enter keeps it)", cx))
                .child(self.suggestion.clone())
                .into_any_element()
        } else {
            column("Suggested", proposal.suggested.clone(), cx).into_any_element()
        };
        div()
            .id(("proposal", index))
            .role(Role::ListItem)
            .aria_label(SharedString::from(format!("{} in {}, score {}, {state}", proposal.key, proposal.language, proposal.score)))
            .flex()
            .flex_col()
            .gap(rems(0.45))
            .p(rems(0.75))
            .rounded(px(8.))
            .border_1()
            .border_color(if proposal.decision == Decision::Accepted { theme.success.fg } else { theme.border })
            .bg(theme.surface)
            .text_size(rems(size::BODY))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.5))
                    .child(badge(theme.info, "globe", proposal.language.clone()))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .font_family(crate::assets::CODE_FONT)
                            .text_size(rems(size::SMALL))
                            .text_color(theme.text)
                            .child(proposal.key.clone()),
                    )
                    .child(badge(tone, "alert", format!("score {}", proposal.score)))
                    .child(badge(state_tone, state_icon, state))
                    .child(
                        button(("accept", index), "Accept")
                            .icon("check")
                            .on_click(cx.listener(move |view, _, _, cx| view.decide(index, Decision::Accepted, cx))),
                    )
                    .child(
                        button(("reject", index), "Reject")
                            .ghost()
                            .icon("close")
                            .on_click(cx.listener(move |view, _, _, cx| view.decide(index, Decision::Rejected, cx))),
                    )
                    .child(
                        button(("edit", index), "Edit")
                            .ghost()
                            .icon("pencil")
                            .on_click(cx.listener(move |view, _, window, cx| view.edit(index, window, cx))),
                    ),
            )
            .children(proposal.issues.iter().map(|issue| {
                div()
                    .flex()
                    .gap(rems(0.4))
                    .text_color(theme.text_muted)
                    .child(icon("info", 0.9, theme.text_faint))
                    .child(format!("{:?}: {}", issue.category, issue.explanation))
            }))
            .child(
                div()
                    .flex()
                    .gap(rems(0.9))
                    .child(column("Source", proposal.source.clone(), cx))
                    .child(column("Current", proposal.current.clone(), cx))
                    .child(suggested),
            )
    }
}

fn field(label: &'static str, value: String, cx: &App) -> impl IntoElement + use<> {
    div()
        .flex()
        .flex_col()
        .gap(rems(0.15))
        .child(ui::label(label, cx))
        .child(div().font_family(crate::assets::CODE_FONT).text_size(rems(size::BODY)).text_color(ui::theme(cx).text).child(value))
}

/// A request that failed and is being made again.
fn retry_line(id: &'static str, retry: String, theme: &Theme) -> impl IntoElement + use<> {
    div()
        .id(id)
        .role(Role::Status)
        .flex()
        .items_start()
        .gap(rems(0.5))
        .text_size(rems(size::SMALL))
        .text_color(theme.warning.fg)
        .child(icon("alert", 0.9, theme.warning.fg))
        .child(div().flex_1().min_w(px(0.)).child(retry))
}

/// A line of progress: a language, a file or a note, a bar, and the count.
fn progress_line(theme: &Theme, language: &str, note: &str, done: usize, total: usize, finished: bool) -> impl IntoElement + use<> {
    let fraction = if total == 0 { 1. } else { done as f32 / total as f32 };
    div()
        .id(SharedString::from(format!("progress-{language}-{note}")))
        .role(Role::ProgressIndicator)
        .aria_label(SharedString::from(format!("{language} {note}: {done} of {total}")))
        .aria_numeric_value(f64::from(fraction * 100.))
        .flex()
        .items_center()
        .gap(rems(0.6))
        .text_size(rems(size::SMALL))
        .text_color(theme.text_muted)
        .child(div().w(rems(3.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme.text).child(language.to_owned()))
        .child(div().w(rems(16.)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(note.to_owned()))
        .child(
            div()
                .flex_1()
                .h(rems(0.5))
                .rounded(px(4.))
                .bg(theme.hover)
                .child(div().h_full().w(relative(fraction)).rounded(px(4.)).bg(if finished { theme.success.fg } else { theme.accent })),
        )
        .child(div().w(rems(5.)).child(format!("{done}/{total}")))
        .child(icon(if finished { "check" } else { "dot" }, 0.9, if finished { theme.success.fg } else { theme.text_faint }))
}

impl Render for AiView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = ui::theme(cx).clone();
        let config_error = self.workspace.read(cx).config_error.is_some();
        div().id("ai").size_full().overflow_y_scroll().child(
            div()
                .flex()
                .flex_col()
                .gap(rems(1.))
                .max_w(rems(72.))
                .mx_auto()
                .p(rems(1.25))
                .when(config_error, |el| {
                    el.child(ui::muted("The configuration has problems: the last valid one is used until they are fixed in Settings.", cx))
                })
                .child(self.provider_card(&theme, cx))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_start()
                        .gap(rems(1.))
                        .child(div().flex_1().min_w(rems(24.)).child(self.translate_card(&theme, cx)))
                        .child(div().flex_1().min_w(rems(24.)).child(self.review_card(&theme, cx))),
                )
                .when(!self.proposals.is_empty(), |el| el.child(self.suggestions(&theme, cx))),
        )
    }
}
