//! The window: the list of projects or an open project, and the shortcuts that work everywhere.

use std::path::PathBuf;

use gpui::{
    App, AppContext, Bounds, Context, Entity, FocusHandle, Focusable, KeyBinding, Subscription, TitlebarOptions, Window, WindowBounds,
    WindowOptions, actions, div, prelude::*, px, size,
};

use crate::home::{self, Home};
use crate::project::{self, ProjectView, Tab};
use crate::workspace::{self, Opened};

actions!(
    translify,
    [FocusNext, FocusPrevious, OpenProject, NewProject, ShowTranslations, ShowHealth, ShowAi, ShowSettings, SaveAll, Find, Quit]
);

const CONTEXT: &str = "Translify";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", FocusNext, Some(CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrevious, Some(CONTEXT)),
        KeyBinding::new(primary!("o"), OpenProject, Some(CONTEXT)),
        KeyBinding::new(primary!("n"), NewProject, Some(CONTEXT)),
        KeyBinding::new(primary!("1"), ShowTranslations, Some(CONTEXT)),
        KeyBinding::new(primary!("2"), ShowHealth, Some(CONTEXT)),
        KeyBinding::new(primary!("3"), ShowAi, Some(CONTEXT)),
        KeyBinding::new(primary!("4"), ShowSettings, Some(CONTEXT)),
        KeyBinding::new(primary!("s"), SaveAll, Some(CONTEXT)),
        KeyBinding::new(primary!("f"), Find, Some(CONTEXT)),
        KeyBinding::new(primary!("q"), Quit, Some(CONTEXT)),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
}

enum Screen {
    Home(Entity<Home>),
    Project(Entity<ProjectView>),
}

pub struct Root {
    focus: FocusHandle,
    home: Entity<Home>,
    screen: Screen,
    _subscriptions: Vec<Subscription>,
}

impl Root {
    fn new(open: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Root {
        let home = cx.new(|cx| Home::new(window, cx));
        let subscription = cx.subscribe_in(&home, window, |root: &mut Root, _, event: &home::Open, window, cx| {
            root.open(event.0.clone(), event.1.clone(), window, cx);
        });
        // Nothing typed is lost: closing the window saves what was not saved.
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            if let Some(root) = this.upgrade() {
                let project = match &root.read(cx).screen {
                    Screen::Project(project) => Some(project.clone()),
                    Screen::Home(_) => None,
                };
                if let Some(project) = project {
                    project.update(cx, |project, cx| project.save_all(cx));
                }
            }
            true
        });
        let mut root =
            Root { focus: cx.focus_handle(), home: home.clone(), screen: Screen::Home(home), _subscriptions: vec![subscription] };
        if let Some(path) = open {
            root.open(path, Vec::new(), window, cx);
        }
        root
    }

    fn open(&mut self, path: PathBuf, mut notes: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = match workspace::open(&path) {
            Ok(Opened::Project(workspace)) => workspace,
            Ok(Opened::Migrated(workspace, migrated)) => {
                notes.extend(migrated);
                workspace
            }
            Err(error) => {
                self.home.update(cx, |home, cx| home.set_error(format!("{error:#}"), Some(path.clone()), cx));
                self.show_home(window, cx);
                return;
            }
        };
        crate::recent::remember(&workspace.root);
        window.set_window_title(&format!("{} - Translify", workspace.name));
        let focus = self.focus.clone();
        let project = cx.new(|cx| ProjectView::new(workspace, notes, focus, window, cx));
        let subscription =
            cx.subscribe_in(&project, window, |root: &mut Root, _, _: &project::Close, window, cx| root.show_home(window, cx));
        self._subscriptions.push(subscription);
        self.screen = Screen::Project(project);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn show_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.home.update(cx, |home, cx| home.refresh(cx));
        self.screen = Screen::Home(self.home.clone());
        window.set_window_title("Translify");
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn project(&self) -> Option<Entity<ProjectView>> {
        match &self.screen {
            Screen::Project(project) => Some(project.clone()),
            Screen::Home(_) => None,
        }
    }

    fn show_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(project) = self.project() {
            project.update(cx, |project, cx| project.show(tab, window, cx));
        }
    }
}

impl Focusable for Root {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Root {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = crate::ui::theme(cx).clone();
        let screen = match &self.screen {
            Screen::Home(home) => home.clone().into_any_element(),
            Screen::Project(project) => project.clone().into_any_element(),
        };
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &FocusPrevious, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(|root, _: &OpenProject, window, cx| {
                if let Some(project) = root.project() {
                    project.update(cx, |project, cx| project.save_all(cx));
                }
                root.show_home(window, cx);
                root.home.update(cx, |home, cx| home.choose_project(window, cx));
            }))
            .on_action(cx.listener(|root, _: &NewProject, window, cx| {
                if let Some(project) = root.project() {
                    project.update(cx, |project, cx| project.save_all(cx));
                }
                root.show_home(window, cx);
                root.home.update(cx, |home, cx| home.focus_folder(window, cx));
            }))
            .on_action(cx.listener(|root, _: &ShowTranslations, window, cx| root.show_tab(Tab::Translations, window, cx)))
            .on_action(cx.listener(|root, _: &ShowHealth, window, cx| root.show_tab(Tab::Health, window, cx)))
            .on_action(cx.listener(|root, _: &ShowAi, window, cx| root.show_tab(Tab::Ai, window, cx)))
            .on_action(cx.listener(|root, _: &ShowSettings, window, cx| root.show_tab(Tab::Settings, window, cx)))
            .on_action(cx.listener(|root, _: &SaveAll, _, cx| {
                if let Some(project) = root.project() {
                    project.update(cx, |project, cx| project.save_all(cx));
                }
            }))
            .on_action(cx.listener(|root, _: &Find, window, cx| {
                if let Some(project) = root.project() {
                    project.update(cx, |project, cx| project.find(window, cx));
                }
            }))
            .size_full()
            .bg(theme.bg)
            .text_color(theme.text)
            .font_family(crate::assets::UI_FONT)
            .child(screen)
    }
}

/// Opens the window, with the project in `open` when given.
pub fn open_window(open: Option<PathBuf>, cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(1360.), px(880.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions { title: Some("Translify".into()), ..Default::default() }),
        app_id: Some("translify".to_string()),
        window_min_size: Some(size(px(960.), px(620.))),
        ..Default::default()
    };
    let opening = cx.open_window(options, move |window, cx| {
        let root = cx.new(|cx| Root::new(open, window, cx));
        window.focus(&root.read(cx).focus_handle(cx), cx);
        root
    });
    cx.spawn(async move |cx| {
        if let Err(error) = opening.await {
            eprintln!("translify-desktop: cannot open a window: {error:#}");
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}
