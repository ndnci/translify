//! An open project: the header, the tabs (Translations, Health, AI, Settings), the status bar,
//! and the watch on the project's files.

use std::time::Duration;

use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Role, SharedString, Subscription, Task, Window, div, prelude::*, px, rems,
};

use crate::ai::AiView;
use crate::health::HealthView;
use crate::settings::SettingsView;
use crate::theme::{Theme, size};
use crate::translations::TranslationsView;
use crate::ui::{self, badge, button, icon, icon_button, tab};
use crate::workspace::{Workspace, plural};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Translations,
    Health,
    Ai,
    Settings,
}

/// Emitted to go back to the list of projects.
pub struct Close;

/// A message for the status bar, emitted by the tabs.
pub struct Notice {
    pub text: String,
    pub error: bool,
}

impl Notice {
    pub fn info(text: impl Into<String>) -> Notice {
        Notice { text: text.into(), error: false }
    }

    pub fn error(text: impl Into<String>) -> Notice {
        Notice { text: text.into(), error: true }
    }
}

/// Emitted to show a key in the Translations tab.
pub struct Reveal(pub String);

/// How often the project's files are checked for changes made elsewhere.
const WATCH: Duration = Duration::from_millis(1000);

pub struct ProjectView {
    workspace: Entity<Workspace>,
    tab: Tab,
    translations: Entity<TranslationsView>,
    health: Entity<HealthView>,
    ai: Entity<AiView>,
    settings: Entity<SettingsView>,
    status: Option<Notice>,
    /// Where focus goes back when the focused element disappears.
    root_focus: FocusHandle,
    _watch: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Close> for ProjectView {}

impl ProjectView {
    pub fn new(
        workspace: Workspace,
        notes: Vec<String>,
        root_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ProjectView {
        let broken = workspace.config_error.is_some();
        let workspace = cx.new(|_| workspace);
        let translations = cx.new(|cx| TranslationsView::new(workspace.clone(), window, cx));
        let health = cx.new(|cx| HealthView::new(workspace.clone(), cx));
        let ai = cx.new(|cx| AiView::new(workspace.clone(), window, cx));
        let settings = cx.new(|cx| SettingsView::new(workspace.clone(), cx));
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe(&translations, |view: &mut ProjectView, _, notice: &Notice, cx| view.notice(notice, cx)));
        subscriptions.push(cx.subscribe(&health, |view: &mut ProjectView, _, notice: &Notice, cx| view.notice(notice, cx)));
        subscriptions.push(cx.subscribe(&ai, |view: &mut ProjectView, _, notice: &Notice, cx| view.notice(notice, cx)));
        subscriptions.push(cx.subscribe(&settings, |view: &mut ProjectView, _, notice: &Notice, cx| view.notice(notice, cx)));
        subscriptions.push(cx.subscribe_in(&health, window, |view: &mut ProjectView, _, reveal: &Reveal, window, cx| {
            view.show(Tab::Translations, window, cx);
            view.translations.update(cx, |translations, cx| translations.reveal(&reveal.0, window, cx));
        }));
        // The header shows what the tabs change: unsaved values, languages, issues.
        subscriptions.push(cx.observe(&translations, |_, _, cx| cx.notify()));
        subscriptions.push(cx.observe(&health, |_, _, cx| cx.notify()));
        subscriptions.push(cx.observe(&settings, |_, _, cx| cx.notify()));
        subscriptions.push(cx.observe(&workspace, |_, _, cx| cx.notify()));
        let watch = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(WATCH).await;
                if this.update(cx, |view, cx| view.watch(cx)).is_err() {
                    break;
                }
            }
        });
        ProjectView {
            workspace,
            tab: if broken { Tab::Settings } else { Tab::Translations },
            translations,
            health,
            ai,
            settings,
            status: (!notes.is_empty()).then(|| Notice::info(notes.join("\n"))),
            root_focus,
            _watch: watch,
            _subscriptions: subscriptions,
        }
    }

    fn notice(&mut self, notice: &Notice, cx: &mut Context<Self>) {
        self.status = Some(Notice { text: notice.text.clone(), error: notice.error });
        cx.notify();
    }

    /// Reads the project again when one of its files changed elsewhere.
    fn watch(&mut self, cx: &mut Context<Self>) {
        if self.workspace.read(cx).changed_on_disk() {
            self.workspace.update(cx, |workspace, cx| {
                workspace.reload();
                cx.notify();
            });
        }
    }

    /// Saves what was typed and not saved: values and the configuration.
    pub fn save_all(&mut self, cx: &mut Context<Self>) {
        self.translations.update(cx, |translations, cx| translations.save(cx));
        self.settings.update(cx, |settings, cx| settings.save(cx));
    }

    /// Shows the search of the Translations tab.
    pub fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show(Tab::Translations, window, cx);
        self.translations.update(cx, |translations, cx| translations.focus_search(window, cx));
    }

    /// Shows `tab`. The tab left may have had the focus (an editor, a field): the window takes
    /// it back, so that shortcuts keep working.
    pub fn show(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        if tab != self.tab {
            window.focus(&self.root_focus, cx);
        }
        self.tab = tab;
        if tab == Tab::Health {
            self.health.update(cx, |health, cx| health.ensure_audit(cx));
        }
        cx.notify();
    }

    fn header(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let workspace = self.workspace.read(cx);
        let (name, root) = (workspace.name.clone(), crate::recent::display(&workspace.root));
        let languages = workspace.languages.len();
        let default_language = workspace.default_language().to_owned();
        let config_error = workspace.config_error.clone();
        let unsaved = self.translations.read(cx).unsaved();
        let config_unsaved = self.settings.read(cx).is_dirty(cx);
        let issues = self.health.read(cx).issue_count();
        let keys = self.translations.read(cx).key_count();
        let tabs: [(Tab, &str, &str, Option<String>); 4] = [
            (Tab::Translations, "tab-translations", "Translations", (unsaved > 0).then(|| unsaved.to_string())),
            (Tab::Health, "tab-health", "Health", issues.filter(|issues| *issues > 0).map(|issues| issues.to_string())),
            (Tab::Ai, "tab-ai", "AI", None),
            (Tab::Settings, "tab-settings", "Settings", (config_unsaved || config_error.is_some()).then(|| "!".to_owned())),
        ];
        div()
            .flex()
            .flex_col()
            .bg(theme.surface_alt)
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.75))
                    .px(rems(1.))
                    .pt(rems(0.75))
                    .pb(rems(0.4))
                    .child(icon_button("back", "chevron-left", "All projects").on_click(cx.listener(|view, _, _, cx| {
                        view.save_all(cx);
                        cx.emit(Close);
                    })))
                    .child(div().flex().flex_col().min_w(px(0.)).flex_1().child(ui::heading(name, 1, cx)).child(ui::small(root, cx)))
                    .child(badge(
                        theme.info,
                        "globe",
                        format!("{} · source {default_language}", plural(languages, "language", "languages")),
                    ))
                    .child(badge(theme.info, "table", plural(keys, "key", "keys")))
                    .children(
                        config_error.map(|error| {
                            badge(theme.danger, "alert", "Configuration has problems").id("config-state").tooltip(ui::tip(error))
                        }),
                    )
                    .when(unsaved > 0, |el| {
                        el.child(
                            button("save-all", "Save")
                                .primary()
                                .icon("save")
                                .description(format!("{} not saved (Ctrl+S)", plural(unsaved, "value", "values")))
                                .on_click(cx.listener(|view, _, _, cx| view.save_all(cx))),
                        )
                    }),
            )
            .child(div().id("tabs").role(Role::TabList).aria_label("Project").flex().gap(rems(0.25)).px(rems(1.)).children(tabs.map(
                |(which, id, label, count)| {
                    let text = match &count {
                        Some(count) => format!("{label} ({count})"),
                        None => label.to_owned(),
                    };
                    tab(id, self.tab == which, text, cx.listener(move |view, _, window, cx| view.show(which, window, cx)), cx)
                },
            )))
    }

    fn status_bar(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let status = self.status.as_ref()?;
        let tone = if status.error { theme.danger } else { theme.success };
        Some(
            div()
                .id("status")
                .role(if status.error { Role::Alert } else { Role::Status })
                .flex()
                .items_start()
                .gap(rems(0.6))
                .px(rems(1.))
                .py(rems(0.5))
                .bg(tone.bg)
                .text_color(tone.fg)
                .text_size(rems(size::BODY))
                .border_b_1()
                .border_color(theme.border)
                .child(icon(if status.error { "alert" } else { "check" }, 1.05, tone.fg))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap(rems(0.2))
                        .children(status.text.lines().map(|line| div().child(SharedString::from(line.to_owned())))),
                )
                .child(icon_button("dismiss", "close", "Dismiss").on_click(cx.listener(|view, _, _, cx| {
                    view.status = None;
                    cx.notify();
                }))),
        )
    }
}

impl Render for ProjectView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = ui::theme(cx).clone();
        let body = match self.tab {
            Tab::Translations => self.translations.clone().into_any_element(),
            Tab::Health => self.health.clone().into_any_element(),
            Tab::Ai => self.ai.clone().into_any_element(),
            Tab::Settings => self.settings.clone().into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(self.header(&theme, cx))
            .children(self.status_bar(&theme, cx))
            .child(div().id("body").role(Role::TabPanel).flex().flex_1().min_h(px(0.)).child(body))
    }
}
