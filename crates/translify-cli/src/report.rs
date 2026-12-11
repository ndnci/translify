//! Terminal output. Colors are dropped when the output is not a terminal or `NO_COLOR` is set.

use std::fmt::Display;
use std::path::Path;

use anstream::{eprintln, println};
use anstyle::{AnsiColor, Style};

pub const ERROR: Style = AnsiColor::Red.on_default().bold();
pub const WARNING: Style = AnsiColor::Yellow.on_default().bold();
pub const INFO: Style = AnsiColor::Blue.on_default().bold();
pub const SUCCESS: Style = AnsiColor::Green.on_default().bold();
pub const ADDED: Style = AnsiColor::Green.on_default();
pub const REMOVED: Style = AnsiColor::Red.on_default();
pub const DIM: Style = Style::new().dimmed();
pub const BOLD: Style = Style::new().bold();

pub fn error(message: impl Display) {
    eprintln!("{ERROR}error{ERROR:#}: {message}");
}

pub fn warning(message: impl Display) {
    eprintln!("{WARNING}warning{WARNING:#}: {message}");
}

pub fn info(message: impl Display) {
    eprintln!("{INFO}ℹ{INFO:#} {message}");
}

pub fn success(message: impl Display) {
    eprintln!("{SUCCESS}✔{SUCCESS:#} {message}");
}

pub fn failure(message: impl Display) {
    eprintln!("{ERROR}✖{ERROR:#} {message}");
}

/// A titled section of a report, on standard output.
pub fn heading(title: impl Display) {
    println!("\n{BOLD}{title}{BOLD:#}");
}

/// `  label  value`, aligned.
pub fn field(label: &str, value: impl Display) {
    println!("  {DIM}{label:<18}{DIM:#} {value}");
}

/// A file written (`+`), changed (`~`) or removed (`-`).
pub fn file_change(sign: char, path: &Path, root: &Path) {
    let shown = portable(path.strip_prefix(root).unwrap_or(path));
    match sign {
        '+' => println!("  {ADDED}+ {shown}{ADDED:#}"),
        '-' => println!("  {REMOVED}- {shown}{REMOVED:#}"),
        _ => println!("  {INFO}~{INFO:#} {shown}"),
    }
}

/// A path with `/` separators, for reports that read the same on every system.
pub fn portable(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// `1 key`, `2 keys`.
pub fn plural(count: usize, singular: &str, plural: &str) -> String {
    format!("{count} {}", if count == 1 { singular } else { plural })
}
