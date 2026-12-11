//! The first screen: recent projects, opening one, and setting Translify up in an application.

use std::path::PathBuf;

use gpui::{
    Context, Entity, EventEmitter, Focusable, FontWeight, PathPromptOptions, Role, SharedString, Window, div, prelude::*, px, rems,
};

use crate::input::{self, TextField};
use crate::recent;
use crate::theme::size;
use crate::ui::{self, button, icon, icon_button};
use crate::workspace::NewProject;

/// Emitted to open the project in a directory; the notes say what was done to it.
pub struct Open(pub PathBuf, pub Vec<String>);

pub struct Home {
    recent: Vec<PathBuf>,
    folder: Entity<TextField>,
    default_language: Entity<TextField>,
    catalogs: Entity<TextField>,
    languages: Entity<TextField>,
    error: Option<String>,
}

impl EventEmitter<Open> for Home {}

impl Home {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Home {
        let folder = cx.new(|cx| TextField::new("Application folder", "/path/to/my-app", cx).with_icon("folder"));
        let default_language = cx.new(|cx| TextField::new("Default language", "en", cx).with_text("en"));
        let catalogs = cx.new(|cx| TextField::new("Catalog folder", "messages", cx).with_text("messages"));
        let languages = cx.new(|cx| TextField::new("Other languages", "fr, de, pt-BR", cx));
        for field in [&folder, &default_language, &catalogs, &languages] {
            cx.subscribe_in(field, window, |home: &mut Home, _, _: &input::Submitted, window, cx| home.create(window, cx)).detach();
            cx.subscribe(field, |home: &mut Home, _, _: &input::Changed, cx| {
                if home.error.take().is_some() {
                    cx.notify();
                }
            })
            .detach();
        }
        Home { recent: recent::list(), folder, default_language, catalogs, languages, error: None }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.recent = recent::list();
        cx.notify();
    }

    /// Shows an error; `folder`, when given, fills the folder of a new project, so that a folder
    /// without Translify can be set up at once.
    pub fn set_error(&mut self, error: impl Into<String>, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        if let Some(folder) = folder {
            self.folder.update(cx, |field, cx| field.set_text(folder.display().to_string(), cx));
        }
        self.error = Some(error.into());
        cx.notify();
    }

    pub fn focus_folder(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.folder.read(cx).focus_handle(cx), cx);
    }

    /// Asks for a directory, then opens it.
    pub fn choose_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths =
            cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Open".into()) });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |_, cx| cx.emit(Open(path, Vec::new())));
            }
        })
        .detach();
    }

    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths =
            cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Choose".into()) });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |home, cx| home.folder.update(cx, |field, cx| field.set_text(path.display().to_string(), cx)));
            }
        })
        .detach();
    }

    fn create(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let text = |field: &Entity<TextField>, cx: &Context<Self>| field.read(cx).content.trim().to_owned();
        let folder = text(&self.folder, cx);
        if folder.is_empty() {
            return self.set_error("Choose the folder of the application to translate.", None, cx);
        }
        let languages: Vec<String> =
            text(&self.languages, cx).split([',', ' ']).map(str::trim).filter(|language| !language.is_empty()).map(str::to_owned).collect();
        let project = NewProject {
            dir: PathBuf::from(&folder),
            default_language: text(&self.default_language, cx),
            catalogs: text(&self.catalogs, cx),
            languages,
        };
        match project.create() {
            Ok(notes) => {
                self.folder.update(cx, |field, cx| field.set_text("", cx));
                self.languages.update(cx, |field, cx| field.set_text("", cx));
                cx.emit(Open(project.dir, notes));
            }
            Err(error) => self.set_error(format!("{error:#}"), None, cx),
        }
    }

    fn recent_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = ui::theme(cx).clone();
        let body = if self.recent.is_empty() {
            div().child(ui::muted("Projects you open or set up appear here.", cx)).into_any_element()
        } else {
            div()
                .id("recent")
                .role(Role::List)
                .aria_label("Recent projects")
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(self.recent.iter().enumerate().map(|(index, root)| {
                    let open = root.clone();
                    let forget = root.clone();
                    let name = root.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                    div()
                        .id(("recent", index))
                        .role(Role::ListItem)
                        .aria_label(SharedString::from(format!("{name}, {}", recent::display(root))))
                        .focusable()
                        .tab_stop(true)
                        .flex()
                        .items_center()
                        .gap(rems(0.75))
                        .px(rems(0.75))
                        .py(rems(0.55))
                        .rounded(px(8.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.hover))
                        .focus_visible(|s| s.bg(theme.hover))
                        .child(icon("folder", 1.15, theme.accent_text))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w(px(0.))
                                .child(div().text_color(theme.text).font_weight(FontWeight::MEDIUM).child(name))
                                .child(ui::small(recent::display(root), cx)),
                        )
                        .child(icon_button(("forget", index), "close", "Remove from the list").on_click(cx.listener(
                            move |home, _, _, cx| {
                                cx.stop_propagation();
                                recent::forget(&forget);
                                home.refresh(cx);
                            },
                        )))
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(Open(open.clone(), Vec::new()))))
                }))
                .into_any_element()
        };
        ui::card(cx)
            .flex_1()
            .min_w(rems(20.))
            .child(
                div().flex().items_center().justify_between().child(ui::heading("Recent projects", 2, cx)).child(
                    button("open", "Open a project")
                        .icon("folder")
                        .description("Choose the folder of a project with .translify/config.yml; a Translify 1 project is migrated")
                        .on_click(cx.listener(|home, _, window, cx| home.choose_project(window, cx))),
                ),
            )
            .child(body)
    }

    fn new_project(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = ui::theme(cx).clone();
        let field = |label: &'static str, field: Entity<TextField>, hint: &'static str, cx: &mut Context<Self>| {
            div().flex().flex_col().gap(rems(0.3)).child(ui::label(label, cx)).child(field).child(ui::small(hint, cx))
        };
        ui::card(cx)
            .w(rems(30.))
            .flex_none()
            .child(ui::heading("New project", 2, cx))
            .child(ui::muted("Sets Translify up in an application, as translify init does, and creates the catalogs of its languages.", cx))
            .child(
                div().flex().flex_col().gap(rems(0.3)).child(ui::label("Application folder", cx)).child(
                    div().flex().gap(rems(0.4)).child(div().flex_1().min_w(px(0.)).child(self.folder.clone())).child(
                        button("choose-folder", "Choose").on_click(cx.listener(|home, _, window, cx| home.choose_folder(window, cx))),
                    ),
                ),
            )
            .child(
                div()
                    .flex()
                    .gap(rems(0.75))
                    .child(div().flex_1().child(field("Default language", self.default_language.clone(), "The source text's", cx)))
                    .child(div().flex_1().child(field("Catalog folder", self.catalogs.clone(), "Inside the application", cx))),
            )
            .child(field("Other languages", self.languages.clone(), "Separated by commas: fr, de, pt-BR", cx))
            .children(self.error.clone().map(|error| {
                div()
                    .id("create-error")
                    .role(Role::Alert)
                    .flex()
                    .gap(rems(0.5))
                    .p(rems(0.6))
                    .rounded(px(8.))
                    .bg(theme.danger.bg)
                    .text_color(theme.danger.fg)
                    .text_size(rems(size::BODY))
                    .child(icon("alert", 1., theme.danger.fg))
                    .child(div().flex_1().min_w(px(0.)).child(error))
            }))
            .child(
                div().flex().justify_end().child(
                    button("create", "Set up Translify")
                        .primary()
                        .icon("folder-plus")
                        .on_click(cx.listener(|home, _, window, cx| home.create(window, cx))),
                ),
            )
    }
}

impl Render for Home {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = ui::theme(cx).clone();
        div().id("home").size_full().overflow_y_scroll().child(
            div()
                .flex()
                .flex_col()
                .gap(rems(1.5))
                .max_w(rems(72.))
                .mx_auto()
                .p(rems(2.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.9))
                        .child(div().flex().items_center().justify_center().size(rems(3.)).rounded(px(12.)).bg(theme.accent).child(icon(
                            "globe",
                            1.6,
                            theme.on_accent,
                        )))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(ui::heading("Translify", 1, cx))
                                .child(ui::muted("Check, fix, translate and review the translations of your application.", cx)),
                        )
                        .child(div().flex_1())
                        .child(ui::small(format!("version {}", env!("CARGO_PKG_VERSION")), cx)),
                )
                .child(div().flex().flex_wrap().items_start().gap(rems(1.25)).child(self.recent_list(cx)).child(self.new_project(cx))),
        )
    }
}
