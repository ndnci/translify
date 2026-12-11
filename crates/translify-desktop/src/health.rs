//! The Health tab: what `translify audit` finds, as counts to open, with the keys one click from
//! the Translations tab and hardcoded text shown in its source; and the fixes, previewed
//! before anything is written.

use gpui::{Context, Entity, EventEmitter, FontWeight, Role, SharedString, Subscription, Task, Window, div, prelude::*, px, rems};

use crate::audit::{self, Change, Health, Preview, Repair};
use crate::project::{Notice, Reveal};
use crate::theme::{Theme, Tone, size};
use crate::ui::{self, badge, button, icon};
use crate::workspace::{Workspace, plural};

/// Items listed per section: the rest is counted.
const SHOWN: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Missing,
    Unused,
    DuplicateValues,
    DuplicateKeys,
    Inconsistencies,
    Hardcoded,
}

impl Section {
    const ALL: [Section; 6] =
        [Section::Missing, Section::Inconsistencies, Section::Unused, Section::DuplicateValues, Section::DuplicateKeys, Section::Hardcoded];

    fn title(self) -> &'static str {
        match self {
            Section::Missing => "Missing keys",
            Section::Unused => "Unused keys",
            Section::DuplicateValues => "Duplicate values",
            Section::DuplicateKeys => "Duplicate keys",
            Section::Inconsistencies => "Language gaps",
            Section::Hardcoded => "Hardcoded text",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Section::Missing => "Keys the code uses that a language's catalog lacks.",
            Section::Unused => "Keys of the catalogs the code does not use.",
            Section::DuplicateValues => "Texts written under several keys of one language.",
            Section::DuplicateKeys => "Keys declared twice in one file: the last one wins.",
            Section::Inconsistencies => "Keys some languages have and others lack.",
            Section::Hardcoded => "Text of the code that is not translated.",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Section::Missing => "section-missing",
            Section::Unused => "section-unused",
            Section::DuplicateValues => "section-duplicate-values",
            Section::DuplicateKeys => "section-duplicate-keys",
            Section::Inconsistencies => "section-gaps",
            Section::Hardcoded => "section-hardcoded",
        }
    }

    fn count(self, health: &Health) -> usize {
        let audit = &health.audit;
        match self {
            Section::Missing => audit.missing_keys.len(),
            Section::Unused => audit.unused_keys.len(),
            Section::DuplicateValues => audit.duplicate_values.len(),
            Section::DuplicateKeys => audit.duplicate_keys.len(),
            Section::Inconsistencies => audit.locale_inconsistencies.len(),
            Section::Hardcoded => audit.hardcoded_text.len(),
        }
    }

    fn tone(self, theme: &Theme) -> Tone {
        match self {
            Section::Missing | Section::DuplicateKeys => theme.danger,
            Section::Hardcoded | Section::Inconsistencies => theme.warning,
            Section::Unused | Section::DuplicateValues => theme.info,
        }
    }
}

/// An item of a section's list.
struct Item {
    /// The key to show in Translations, if the item is about one.
    key: Option<String>,
    title: String,
    detail: String,
}

pub struct HealthView {
    workspace: Entity<Workspace>,
    /// The workspace generation the audit was made on.
    generation: u64,
    health: Option<Health>,
    running: Option<Task<()>>,
    section: Section,
    /// The hardcoded text whose source is shown.
    opened: Option<usize>,
    preview: Option<Preview>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Notice> for HealthView {}
impl EventEmitter<Reveal> for HealthView {}

impl HealthView {
    pub fn new(workspace: Entity<Workspace>, cx: &mut Context<Self>) -> HealthView {
        let subscriptions = vec![cx.observe(&workspace, |view: &mut HealthView, _, cx| {
            // Once audited, the counts follow the project's changes.
            if view.health.is_some() {
                view.ensure_audit(cx);
            }
        })];
        HealthView {
            workspace,
            generation: 0,
            health: None,
            running: None,
            section: Section::Missing,
            opened: None,
            preview: None,
            _subscriptions: subscriptions,
        }
    }

    /// The issues found, once the project was audited.
    pub fn issue_count(&self) -> Option<usize> {
        self.health.as_ref().map(|health| health.audit.issue_count())
    }

    /// Audits the project unless the last audit is current or one is running.
    pub fn ensure_audit(&mut self, cx: &mut Context<Self>) {
        let generation = self.workspace.read(cx).generation;
        if self.running.is_some() || (self.health.is_some() && self.generation == generation) {
            return;
        }
        self.audit(cx);
    }

    fn audit(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        let generation = workspace.generation;
        let (root, config, files) = (workspace.root.clone(), workspace.config.clone(), workspace.files.clone());
        let work = cx.background_executor().spawn(async move { audit::run(&root, &config, &files) });
        self.running = Some(cx.spawn(async move |this, cx| {
            let health = work.await;
            this.update(cx, |view, cx| {
                view.running = None;
                view.health = Some(health);
                view.generation = generation;
                view.opened = None;
                cx.notify();
                // The project changed while it was audited.
                if view.workspace.read(cx).generation != generation {
                    view.ensure_audit(cx);
                }
            })
            .ok();
        }));
        cx.notify();
    }

    fn preview(&mut self, repair: Repair, cx: &mut Context<Self>) {
        let Some(health) = &self.health else { return };
        let workspace = self.workspace.read(cx);
        match audit::preview(repair, &workspace.root, &workspace.config, &workspace.files, &health.calls) {
            Ok(preview) if preview.plan.writes.is_empty() && preview.plan.removals.is_empty() => {
                self.preview = None;
                cx.emit(Notice::info(format!("{}: nothing to change.", repair.title())));
            }
            Ok(preview) => self.preview = Some(preview),
            Err(error) => cx.emit(Notice::error(format!("{error:#}"))),
        }
        cx.notify();
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = self.preview.take() else { return };
        match preview.plan.apply() {
            Ok(()) => {
                cx.emit(Notice::info(format!("{} Done.", preview.summary)));
                self.workspace.update(cx, |workspace, cx| {
                    workspace.reload();
                    cx.notify();
                });
            }
            Err(error) => cx.emit(Notice::error(format!("{error:#}"))),
        }
        cx.notify();
    }

    fn items(&self, health: &Health, workspace: &Workspace) -> Vec<Item> {
        let audit = &health.audit;
        let relative = |path: &std::path::Path| workspace.relative(path);
        match self.section {
            Section::Missing => audit
                .missing_keys
                .iter()
                .map(|missing| Item {
                    key: Some(missing.key.clone()),
                    title: missing.key.clone(),
                    detail: format!(
                        "{} · {} · used in {}:{}",
                        missing.language,
                        relative(&missing.file),
                        relative(&missing.source_file),
                        missing.source_line
                    ),
                })
                .collect(),
            Section::Unused => audit
                .unused_keys
                .iter()
                .map(|unused| Item {
                    key: Some(unused.key.clone()),
                    title: unused.key.clone(),
                    detail: format!("{} · {} · {}", unused.language, relative(&unused.file), unused.value),
                })
                .collect(),
            Section::DuplicateValues => audit
                .duplicate_values
                .iter()
                .map(|duplicate| Item {
                    key: duplicate.keys.first().cloned(),
                    title: format!("\u{201c}{}\u{201d}", duplicate.value),
                    detail: format!("{} · {} · {}", duplicate.language, relative(&duplicate.file), duplicate.keys.join(", ")),
                })
                .collect(),
            Section::DuplicateKeys => audit
                .duplicate_keys
                .iter()
                .map(|duplicate| Item {
                    key: Some(duplicate.key.clone()),
                    title: duplicate.key.clone(),
                    detail: format!(
                        "{} · lines {}",
                        relative(&duplicate.file),
                        duplicate.occurrences.iter().map(|position| position.line.to_string()).collect::<Vec<_>>().join(", ")
                    ),
                })
                .collect(),
            Section::Inconsistencies => audit
                .locale_inconsistencies
                .iter()
                .map(|gap| Item {
                    key: Some(gap.key.clone()),
                    title: gap.key.clone(),
                    detail: format!("missing in {} · present in {}", gap.missing_in.join(", "), gap.present_in.join(", ")),
                })
                .collect(),
            Section::Hardcoded => audit
                .hardcoded_text
                .iter()
                .map(|entry| Item { key: None, title: entry.key.clone(), detail: format!("{}:{}", relative(&entry.file), entry.line) })
                .collect(),
        }
    }

    fn cards(&self, health: &Health, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div().id("health-cards").role(Role::TabList).aria_label("Findings").flex().flex_wrap().gap(rems(0.75)).children(Section::ALL.map(
            |section| {
                let count = section.count(health);
                let selected = self.section == section;
                let tone = if count == 0 { theme.success } else { section.tone(theme) };
                div()
                    .id(section.id())
                    .role(Role::Tab)
                    .aria_selected(selected)
                    .aria_label(SharedString::from(format!("{}: {count}", section.title())))
                    .focusable()
                    .tab_stop(true)
                    .flex()
                    .flex_col()
                    .gap(rems(0.2))
                    .flex_1()
                    .min_w(rems(9.))
                    .p(rems(0.85))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(if selected { theme.accent } else { theme.border })
                    .when(selected, |el| el.border_2())
                    .bg(theme.surface)
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .focus_visible(|style| style.border_2().border_color(theme.focus))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.4))
                            .child(icon(if count == 0 { "check" } else { "alert" }, 1., tone.fg))
                            .child(
                                div().text_size(rems(1.6)).font_weight(FontWeight::BOLD).text_color(theme.text).child(count.to_string()),
                            ),
                    )
                    .child(
                        div().text_size(rems(size::BODY)).font_weight(FontWeight::SEMIBOLD).text_color(theme.text).child(section.title()),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.section = section;
                        view.opened = None;
                        cx.notify();
                    }))
            },
        ))
    }

    fn list(&self, health: &Health, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let workspace = self.workspace.read(cx);
        let items = self.items(health, workspace);
        let total = items.len();
        let section = self.section;
        let source = self
            .opened
            .and_then(|index| health.audit.hardcoded_text.get(index))
            .map(|entry| (entry.line, audit::source_lines(&entry.file, entry.line, 3)));
        ui::card(cx)
            .child(ui::heading(format!("{} ({total})", section.title()), 2, cx))
            .child(ui::muted(
                match section {
                    Section::Hardcoded => format!("{} Click one to see its source.", section.description()),
                    _ => format!("{} Click one to open it in Translations.", section.description()),
                },
                cx,
            ))
            .when(total == 0, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.4))
                        .text_color(theme.success.fg)
                        .child(icon("check", 1., theme.success.fg))
                        .child("Nothing found."),
                )
            })
            .child(
                div()
                    .id("health-items")
                    .role(Role::List)
                    .aria_label(section.title())
                    .flex()
                    .flex_col()
                    .children(items.into_iter().take(SHOWN).enumerate().map(|(index, item)| {
                        let opened = section == Section::Hardcoded && self.opened == Some(index);
                        let key = item.key.clone();
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id(("health-item", index))
                                    .role(Role::ListItem)
                                    .aria_label(SharedString::from(format!("{}, {}", item.title, item.detail)))
                                    .focusable()
                                    .tab_stop(true)
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.75))
                                    .px(rems(0.6))
                                    .py(rems(0.4))
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .hover(|style| style.bg(theme.hover))
                                    .focus_visible(|style| style.bg(theme.hover).border_1().border_color(theme.focus))
                                    .when(opened, |el| el.bg(theme.selection))
                                    .child(icon(if key.is_some() { "table" } else { "file" }, 0.95, theme.text_faint))
                                    .child(
                                        div()
                                            .flex_none()
                                            .max_w(rems(26.))
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .font_family(crate::assets::CODE_FONT)
                                            .text_size(rems(size::SMALL))
                                            .text_color(theme.text)
                                            .child(item.title),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_size(rems(size::SMALL))
                                            .text_color(theme.text_muted)
                                            .child(item.detail),
                                    )
                                    .on_click(cx.listener(move |view, _, _, cx| match &key {
                                        Some(key) => cx.emit(Reveal(key.clone())),
                                        None => {
                                            view.opened = if view.opened == Some(index) { None } else { Some(index) };
                                            cx.notify();
                                        }
                                    })),
                            )
                            .when(opened, |el| el.children(source.clone().map(|(line, lines)| code(theme, line as usize, lines))))
                    }))
                    .when(total > SHOWN, |el| el.child(ui::small(format!("And {} more.", total - SHOWN), cx))),
            )
    }

    fn fixes(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let ready = self.health.is_some();
        ui::card(cx)
            .child(ui::heading("Fixes", 2, cx))
            .child(ui::muted("Each fix shows what it would change first: nothing is written before you apply it.", cx))
            .children(Repair::ALL.map(|repair| {
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.75))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap(rems(0.1))
                            .child(
                                div()
                                    .text_color(theme.text)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(rems(size::BODY))
                                    .child(repair.title()),
                            )
                            .child(ui::small(repair.description(), cx)),
                    )
                    .child(
                        button(repair_id(repair), "Preview")
                            .icon("eye")
                            .disabled(!ready)
                            .description(format!("Show what {} changes", repair.title().to_lowercase()))
                            .on_click(cx.listener(move |view, _, _, cx| view.preview(repair, cx))),
                    )
            }))
    }

    fn preview_card(&self, preview: &Preview, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        ui::card(cx)
            .id("fix-preview")
            .role(Role::Region)
            .aria_label("Fix preview")
            .border_color(theme.accent)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.5))
                    .child(div().flex_1().min_w(px(0.)).child(ui::heading(preview.repair.title(), 2, cx)))
                    .child(button("discard-fix", "Cancel").ghost().icon("close").on_click(cx.listener(|view, _, _, cx| {
                        view.preview = None;
                        cx.notify();
                    })))
                    .child(
                        button("apply-fix", "Apply")
                            .primary()
                            .icon("check")
                            .description("Write these changes")
                            .on_click(cx.listener(|view, _, _, cx| view.apply(cx))),
                    ),
            )
            .child(div().text_color(theme.text).text_size(rems(size::BODY)).child(preview.summary.clone()))
            .children(preview.files.iter().map(|file| {
                let (tone, word) = match file.change {
                    Change::Created => (theme.success, "created"),
                    Change::Modified => (theme.info, "modified"),
                    Change::Removed => (theme.danger, "removed"),
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(rems(0.3))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.5))
                            .child(icon("file", 0.95, theme.text_faint))
                            .child(
                                div()
                                    .font_family(crate::assets::CODE_FONT)
                                    .text_size(rems(size::SMALL))
                                    .text_color(theme.text)
                                    .child(file.path.clone()),
                            )
                            .child(badge(tone, "dot", word))
                            .child(ui::small(format!("+{} −{}", file.added, file.removed), cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .p(rems(0.5))
                            .rounded(px(6.))
                            .bg(theme.surface_alt)
                            .font_family(crate::assets::CODE_FONT)
                            .text_size(rems(size::SMALL))
                            .children(file.lines.iter().map(|line| {
                                let tone = if line.added { theme.success } else { theme.danger };
                                div()
                                    .flex()
                                    .gap(rems(0.5))
                                    .px(rems(0.3))
                                    .bg(tone.bg)
                                    .text_color(tone.fg)
                                    .child(if line.added { "+" } else { "−" })
                                    .child(
                                        div()
                                            .whitespace_nowrap()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .text_color(theme.text)
                                            .child(line.text.clone()),
                                    )
                            }))
                            .when(file.added + file.removed > file.lines.len(), |el| {
                                el.child(
                                    div()
                                        .text_color(theme.text_muted)
                                        .child(format!("… {} more lines", file.added + file.removed - file.lines.len())),
                                )
                            }),
                    )
            }))
    }
}

fn repair_id(repair: Repair) -> &'static str {
    match repair {
        Repair::AddMissing => "preview-add-missing",
        Repair::AuditFix => "preview-audit-fix",
        Repair::Optimize => "preview-optimize",
    }
}

/// Numbered source lines, the one found highlighted.
fn code(theme: &Theme, found: usize, lines: Vec<(usize, String)>) -> impl IntoElement + use<> {
    div()
        .ml(rems(2.))
        .mb(rems(0.4))
        .p(rems(0.5))
        .rounded(px(6.))
        .bg(theme.surface_alt)
        .font_family(crate::assets::CODE_FONT)
        .text_size(rems(size::SMALL))
        .children(lines.into_iter().map(|(number, text)| {
            div()
                .flex()
                .gap(rems(0.75))
                .when(number == found, |el| el.bg(theme.warning.bg))
                .child(div().w(rems(2.5)).flex_none().text_color(theme.text_faint).child(number.to_string()))
                .child(div().whitespace_nowrap().text_color(theme.text).child(text))
        }))
}

impl Render for HealthView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = ui::theme(cx).clone();
        let running = self.running.is_some();
        let health = self.health.clone();
        let summary = health.as_ref().map(|health| {
            let errors = if health.errors.is_empty() {
                String::new()
            } else {
                format!(", {} could not be read", plural(health.errors.len(), "file", "files"))
            };
            format!(
                "{} read{errors}; {} found.",
                plural(health.source_files, "source file", "source files"),
                plural(health.audit.issue_count(), "issue", "issues")
            )
        });
        div().id("health").size_full().overflow_y_scroll().child(
            div()
                .flex()
                .flex_col()
                .gap(rems(1.))
                .max_w(rems(80.))
                .mx_auto()
                .p(rems(1.25))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.75))
                        .child(icon("pulse", 1.2, theme.accent_text))
                        .child(div().flex_1().min_w(px(0.)).flex().flex_col().child(ui::heading("Audit", 2, cx)).child(ui::small(
                            if running {
                                "Reading the source files and the catalogs…".to_owned()
                            } else {
                                summary.clone().unwrap_or_default()
                            },
                            cx,
                        )))
                        .child(
                            button("audit", if running { "Auditing…" } else { "Audit again" }).icon("refresh").disabled(running).on_click(
                                cx.listener(|view, _, _, cx| {
                                    if view.running.is_none() {
                                        view.audit(cx);
                                    }
                                }),
                            ),
                        ),
                )
                .children(self.preview.clone().map(|preview| self.preview_card(&preview, &theme, cx)))
                .children(health.as_ref().map(|health| self.cards(health, &theme, cx)))
                .children(health.as_ref().map(|health| {
                    div()
                        .flex()
                        .items_start()
                        .gap(rems(1.))
                        .child(div().flex_1().min_w(px(0.)).child(self.list(health, &theme, cx)))
                        .child(div().w(rems(24.)).flex_none().child(self.fixes(&theme, cx)))
                }))
                .children(health.iter().flat_map(|health| health.errors.iter()).take(20).map(|(path, error)| {
                    div()
                        .flex()
                        .gap(rems(0.4))
                        .text_size(rems(size::SMALL))
                        .text_color(theme.warning.fg)
                        .child(icon("alert", 0.9, theme.warning.fg))
                        .child(format!("{}: {error}", path.display()))
                })),
        )
    }
}
