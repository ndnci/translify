//! `translify-desktop`: Translify's desktop application. Edit every language of a project side by
//! side, check its health and fix it, translate and review it with AI, and edit its
//! configuration with live checking.
//!
//! Usage: `translify-desktop [DIR]` opens the project in DIR, or the list of projects.

// A window application on Windows: no console opens with it.
#![cfg_attr(windows, windows_subsystem = "windows")]

/// A shortcut with the platform's primary modifier: Cmd on macOS, Ctrl elsewhere.
#[cfg(target_os = "macos")]
macro_rules! primary {
    ($key:literal) => {
        concat!("cmd-", $key)
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! primary {
    ($key:literal) => {
        concat!("ctrl-", $key)
    };
}

mod ai;
mod app;
mod assets;
mod audit;
mod editor;
mod grid;
mod health;
mod home;
mod input;
mod jobs;
mod project;
mod recent;
mod settings;
mod theme;
mod translations;
mod ui;
mod validate;
mod workspace;

use std::path::PathBuf;

use gpui::App;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("translify-desktop {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "translify-desktop {}\n\nUsage: translify-desktop [DIR]\n\nOpens the Translify project in DIR, or the list of projects.",
            env!("CARGO_PKG_VERSION")
        );
        return;
    }
    let open = args.iter().find(|a| !a.starts_with('-')).map(PathBuf::from);

    gpui_platform::application().with_assets(assets::Assets).run(move |cx: &mut App| {
        if let Err(error) = cx.text_system().add_fonts(assets::FONTS.iter().map(|font| std::borrow::Cow::Borrowed(*font)).collect()) {
            eprintln!("translify-desktop: the interface font could not be loaded ({error}); using the system's");
        }
        cx.set_global(theme::Theme::for_appearance(cx.window_appearance()));
        input::bind_keys(cx);
        editor::bind_keys(cx);
        translations::bind_keys(cx);
        app::bind_keys(cx);
        app::open_window(open, cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
    });
}
