//! The Settings tab: `.translify/config.yml` in an editor, checked as it is typed, each
//! problem marked on its line.

use std::time::Duration;

use gpui::{
    App, AppContext, Context, Entity, EventEmitter, Focusable, Role, SharedString, Subscription, Task, Window, div, prelude::*, px, rems,
};

use crate::editor::{self, Editor, Mark};
use crate::project::Notice;
use crate::theme::size;
use crate::ui::{self, button, icon};
use crate::validate::{self, Problem};
use crate::workspace::{Workspace, plural};

/// How long typing pauses before the text is checked.
const CHECK_DELAY: Duration = Duration::from_millis(250);

pub struct SettingsView {
    workspace: Entity<Workspace>,
    editor: Entity<Editor>,
    /// The text on disk, as last read or saved.
    saved: String,
    problems: Vec<Problem>,
    _check: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Notice> for SettingsView {}

impl SettingsView {
    pub fn new(workspace: Entity<Workspace>, cx: &mut Context<Self>) -> SettingsView {
        let saved = std::fs::read_to_string(workspace.read(cx).config_path()).unwrap_or_default().replace("\r\n", "\n");
        let editor = cx.new(|cx| Editor::new(saved.clone(), cx));
        let subscriptions = vec![
            cx.subscribe(&editor, |view: &mut SettingsView, _, _: &editor::Changed, cx| {
                view.schedule_check(cx);
                cx.notify();
            }),
            cx.subscribe(&editor, |view: &mut SettingsView, _, _: &editor::SaveRequested, cx| view.save(cx)),
            // The problem of the cursor's line is shown under the editor.
            cx.observe(&editor, |_, _, cx| cx.notify()),
            cx.observe(&workspace, |view: &mut SettingsView, _, cx| view.follow_disk(cx)),
        ];
        let mut view = SettingsView { workspace, editor, saved, problems: Vec::new(), _check: None, _subscriptions: subscriptions };
        view.check(cx);
        view
    }

    /// Whether the editor holds changes not saved.
    pub fn is_dirty(&self, cx: &App) -> bool {
        self.editor.read(cx).text() != self.saved
    }

    /// The file changed on disk: the editor follows unless it holds changes of its own.
    fn follow_disk(&mut self, cx: &mut Context<Self>) {
        let Ok(text) = std::fs::read_to_string(self.workspace.read(cx).config_path()) else { return };
        let text = text.replace("\r\n", "\n");
        if text == self.saved {
            return;
        }
        if !self.is_dirty(cx) {
            self.editor.update(cx, |editor, cx| {
                editor.load(text.clone());
                cx.notify();
            });
            self.saved = text;
            self.check(cx);
        }
    }

    fn schedule_check(&mut self, cx: &mut Context<Self>) {
        self._check = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CHECK_DELAY).await;
            this.update(cx, |view, cx| view.check(cx)).ok();
        }));
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        self.problems = validate::check(self.editor.read(cx).text());
        let marks = self
            .problems
            .iter()
            .filter_map(|problem| problem.line.map(|line| Mark { line, error: true, message: problem.message.clone() }))
            .collect();
        self.editor.update(cx, |editor, cx| editor.set_marks(marks, cx));
        cx.notify();
    }

    /// Writes the editor's text, problems or not: until they are fixed the project keeps its
    /// last valid configuration.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        if !self.is_dirty(cx) {
            return;
        }
        let text = self.editor.read(cx).text().to_owned();
        match self.workspace.read(cx).save_config(&text) {
            Ok(()) => {
                self.saved = text;
                self.check(cx);
                cx.emit(if self.problems.is_empty() {
                    Notice::info("Saved the configuration.")
                } else {
                    Notice::error(format!(
                        "Saved the configuration with {}: the last valid one is used until they are fixed.",
                        plural(self.problems.len(), "problem", "problems")
                    ))
                });
                self.workspace.update(cx, |workspace, cx| {
                    workspace.reload();
                    cx.notify();
                });
            }
            Err(error) => cx.emit(Notice::error(format!("{error:#}"))),
        }
        cx.notify();
    }

    fn revert(&mut self, cx: &mut Context<Self>) {
        let text = self.saved.clone();
        self.editor.update(cx, |editor, cx| {
            editor.load(text);
            cx.notify();
        });
        self.check(cx);
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = ui::theme(cx).clone();
        let dirty = self.is_dirty(cx);
        let path = translify_config::FILE;
        let at_cursor = self.editor.read(cx).mark_at_cursor().cloned();
        let editor_focused = self.editor.read(cx).focus_handle(cx).is_focused(window);
        let problems = self.problems.clone();
        div()
            .flex()
            .size_full()
            .min_h(px(0.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.6))
                            .px(rems(1.))
                            .py(rems(0.5))
                            .border_b_1()
                            .border_color(theme.border)
                            .child(icon("settings", 1., theme.text_muted))
                            .child(div().font_family(crate::assets::CODE_FONT).text_size(rems(size::SMALL)).text_color(theme.text).child(path))
                            .when(dirty, |el| el.child(ui::badge(theme.warning, "dot", "Not saved")))
                            .child(div().flex_1())
                            .child(button("revert-config", "Revert").ghost().icon("refresh").disabled(!dirty).description("Go back to the saved file").on_click(cx.listener(|view, _, _, cx| view.revert(cx))))
                            .child(button("save-config", "Save").primary().icon("save").disabled(!dirty).description("Save the configuration (Ctrl+S)").on_click(cx.listener(|view, _, _, cx| view.save(cx)))),
                    )
                    .child(div().flex_1().min_h(px(0.)).child(self.editor.clone()))
                    .children(at_cursor.filter(|_| editor_focused).map(|mark| {
                        div()
                            .id("mark-at-cursor")
                            .role(Role::Alert)
                            .flex()
                            .gap(rems(0.5))
                            .px(rems(1.))
                            .py(rems(0.4))
                            .bg(theme.danger.bg)
                            .text_color(theme.danger.fg)
                            .text_size(rems(size::SMALL))
                            .child(icon("alert", 0.95, theme.danger.fg))
                            .child(format!("Line {}: {}", mark.line + 1, mark.message))
                    })),
            )
            .child(
                div()
                    .id("config-problems")
                    .role(Role::List)
                    .aria_label("Configuration problems")
                    .w(rems(22.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(rems(0.5))
                    .p(rems(1.))
                    .border_l_1()
                    .border_color(theme.border)
                    .bg(theme.surface_alt)
                    .overflow_y_scroll()
                    .child(ui::heading(if problems.is_empty() { "No problems".to_owned() } else { format!("Problems ({})", problems.len()) }, 2, cx))
                    .when(problems.is_empty(), |el| {
                        el.child(div().flex().items_start().gap(rems(0.4)).text_size(rems(size::BODY)).text_color(theme.success.fg).child(icon("check", 1., theme.success.fg)).child("Translify accepts this configuration."))
                    })
                    .children(problems.into_iter().enumerate().map(|(index, problem)| {
                        let line = problem.line;
                        let label = match line {
                            Some(line) => format!("Line {}", line + 1),
                            None => "Whole file".to_owned(),
                        };
                        div()
                            .id(("config-problem", index))
                            .role(Role::ListItem)
                            .aria_label(SharedString::from(format!("{label}: {}", problem.message)))
                            .focusable()
                            .tab_stop(line.is_some())
                            .flex()
                            .flex_col()
                            .gap(rems(0.15))
                            .p(rems(0.55))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.surface)
                            .text_size(rems(size::SMALL))
                            .when(line.is_some(), |el| el.cursor_pointer().hover(|style| style.bg(theme.hover)))
                            .focus_visible(|style| style.border_2().border_color(theme.focus))
                            .child(div().flex().items_center().gap(rems(0.35)).text_color(theme.danger.fg).child(icon("alert", 0.9, theme.danger.fg)).child(label))
                            .child(div().text_color(theme.text).child(problem.message))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if let Some(line) = line {
                                    view.editor.update(cx, |editor, cx| editor.go_to_line(line, window, cx));
                                }
                            }))
                    }))
                    .child(div().mt(rems(0.5)).child(ui::small("Every setting is described in the configuration reference of the documentation. Saving with problems keeps the last valid configuration in use.", cx))),
            )
    }
}
