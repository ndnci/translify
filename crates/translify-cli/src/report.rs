//! Terminal output. Colors are dropped when the output is not a terminal or `NO_COLOR` is set.

use std::fmt::Display;
use std::io::{self, IsTerminal};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use anstream::{eprint, eprintln, println};
use anstyle::{AnsiColor, Style};
use translify_ai::{Pause, Retry};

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

/// A request to the AI provider about to be made again: always said, on a line of its own, so
/// that a stalled provider never looks like a frozen command.
pub fn retry(retry: &Retry) {
    if io::stderr().is_terminal() {
        // Replaces the progress line, drawn again with the next event.
        eprint!("\r\x1b[2K");
    }
    warning(retry);
}

/// How often the time left before a rate limit resets is written outside a terminal.
const PAUSE_INTERVAL: Duration = Duration::from_secs(600);

/// Tells the waits for rate limits: why, until when, and the translations done and left. In a
/// terminal the time left is then counted down on one line; elsewhere, it is told now and then.
pub fn pauses() -> impl Fn(&Pause) + Send + Sync + 'static {
    let terminal = io::stderr().is_terminal();
    let told = Mutex::new(None);
    move |pause| {
        let Ok(mut told) = told.lock() else { return };
        match pause_line(pause, terminal, &mut told) {
            PauseLine::Start => {
                if terminal {
                    eprint!("\r\x1b[2K");
                }
                warning(pause);
            }
            PauseLine::Rewritten => eprint!("\r\x1b[2K{INFO}Paused{INFO:#}: {}", pause.status()),
            PauseLine::Told => info(format!("Still paused by the rate limit: {}", pause.status())),
            PauseLine::End => {
                if terminal {
                    eprint!("\r\x1b[2K");
                }
                info(format!("The wait is over: {}", pause.status()));
            }
            PauseLine::None => {}
        }
    }
}

/// What to write about a pause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PauseLine {
    Start,
    Rewritten,
    Told,
    End,
    None,
}

/// `told` holds the time left when a line was last written, `None` between two pauses.
fn pause_line(pause: &Pause, terminal: bool, told: &mut Option<Duration>) -> PauseLine {
    let line = match *told {
        _ if pause.left.is_zero() => PauseLine::End,
        None => PauseLine::Start,
        Some(_) if terminal => PauseLine::Rewritten,
        Some(last) if last.saturating_sub(pause.left) >= PAUSE_INTERVAL => PauseLine::Told,
        Some(_) => PauseLine::None,
    };
    match line {
        PauseLine::End => *told = None,
        PauseLine::None => {}
        _ => *told = Some(pause.left),
    }
    line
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

/// A path relative to the project root, with `/` separators; the path itself when outside it.
pub fn relative(path: &Path, root: &Path) -> String {
    portable(path.strip_prefix(root).unwrap_or(path))
}

/// `  … and 3 more`, under a list cut at `shown` items.
pub fn more(total: usize, shown: usize, indent: &str, what: &str) {
    if total > shown {
        println!("{indent}{DIM}… and {} more{what}{DIM:#}", total - shown);
    }
}

/// A table with a bold header row, columns padded to their widest cell. `style` colors a cell
/// from its column and text.
pub fn table(headers: &[&str], rows: &[Vec<String>], style: impl Fn(usize, &str) -> Style) {
    let widths: Vec<usize> = headers
        .iter()
        .enumerate()
        .map(|(column, header)| rows.iter().map(|row| width(&row[column])).max().unwrap_or(0).max(width(header)))
        .collect();
    let last = headers.len().saturating_sub(1);
    let header: Vec<String> = headers
        .iter()
        .zip(&widths)
        .enumerate()
        .map(|(column, (header, width))| {
            format!("{BOLD}{}{BOLD:#}", if column == last { (*header).to_owned() } else { pad(header, *width) })
        })
        .collect();
    println!("  {}", header.join("  "));
    let rule: Vec<String> = widths.iter().map(|width| format!("{DIM}{}{DIM:#}", "─".repeat(*width))).collect();
    println!("  {}", rule.join("  "));
    for row in rows {
        let cells: Vec<String> = row
            .iter()
            .enumerate()
            .map(|(column, cell)| {
                let cell_style = style(column, cell);
                let text = if column + 1 == row.len() { cell.clone() } else { pad(cell, widths[column]) };
                format!("{cell_style}{text}{cell_style:#}")
            })
            .collect();
        println!("  {}", cells.join("  "));
    }
}

/// The width of a cell, in characters.
pub fn width(text: &str) -> usize {
    text.chars().count()
}

/// `text` padded with spaces to `width` characters.
pub fn pad(text: &str, width: usize) -> String {
    format!("{text}{}", " ".repeat(width.saturating_sub(self::width(text))))
}

/// The first `limit` characters of a value, quoted, on one line.
pub fn excerpt(text: &str, limit: usize) -> String {
    let flat = text.replace(['\n', '\r'], " ");
    if flat.chars().count() > limit { format!("\"{}…\"", flat.chars().take(limit).collect::<String>()) } else { format!("\"{flat}\"") }
}

/// A count with thousands separators, as `toLocaleString("en-US")` writes it.
pub fn thousands(count: u64) -> String {
    let digits = count.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// A cost in US dollars: four decimals, six below a cent.
pub fn usd(value: f64) -> String {
    let decimals = if value > 0.0 && value < 0.01 { 6 } else { 4 };
    format!("${value:.decimals$}")
}

/// Tokens and cost of AI requests, as a section.
pub fn usage(usage: &translify_ai::Usage) {
    heading("AI usage");
    for (label, count) in
        [("Prompt tokens", usage.prompt_tokens), ("Completion tokens", usage.completion_tokens), ("Total tokens", usage.total_tokens)]
    {
        if let Some(count) = count {
            field(label, thousands(count));
        }
    }
    if let Some(cost) = usage.cost_usd {
        field("Cost", usd(cost));
    }
}

/// Tokens and cost of AI requests, on one line: `1,234 tokens / $0.0012`.
pub fn usage_inline(usage: &translify_ai::Usage) -> String {
    let mut parts = Vec::new();
    if let Some(total) = usage.total_tokens {
        parts.push(format!("{} tokens", thousands(total)));
    }
    if let Some(cost) = usage.cost_usd {
        parts.push(usd(cost));
    }
    parts.join(" / ")
}

/// Writes a report for CI: JSON when the file name ends in `.json`, otherwise an indented plain
/// text listing, as Translify 1 writes them. A relative path is relative to the current
/// directory.
pub fn write_output(path: &Path, data: &serde_json::Value) -> anyhow::Result<()> {
    use anyhow::Context;
    let json = path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("json"));
    let text = if json { serde_json::to_string_pretty(data)? + "\n" } else { plain_text(data, "") };
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).with_context(|| format!("cannot create {}", parent.display()))?;
    }
    std::fs::write(path, text).with_context(|| format!("cannot write {}", path.display()))
}

fn plain_text(data: &serde_json::Value, indent: &str) -> String {
    use serde_json::Value;
    let mut out = String::new();
    let Value::Object(object) = data else { return format!("{indent}{data}\n") };
    for (key, value) in object {
        match value {
            Value::Array(items) => {
                out.push_str(&format!("{indent}{key}: {}\n", plural(items.len(), "item", "items")));
                for item in items {
                    let text = match item {
                        Value::String(text) => text.clone(),
                        other => other.to_string(),
                    };
                    out.push_str(&format!("{indent}  - {text}\n"));
                }
            }
            Value::Object(_) => {
                out.push_str(&format!("{indent}{key}:\n"));
                out.push_str(&plain_text(value, &format!("{indent}  ")));
            }
            Value::String(text) => out.push_str(&format!("{indent}{key}: {text}\n")),
            Value::Null => out.push_str(&format!("{indent}{key}: null\n")),
            other => out.push_str(&format!("{indent}{key}: {other}\n")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_a_long_wait_without_flooding_the_logs() {
        let lines = |terminal| {
            let mut told = None;
            let until = std::time::SystemTime::now() + Duration::from_secs(1_500);
            (0..=1_500)
                .rev()
                .map(|left| Pause { reason: "limited".into(), left: Duration::from_secs(left), until, progress: None })
                .map(|pause| (pause.left.as_secs(), pause_line(&pause, terminal, &mut told)))
                .filter(|(_, line)| *line != PauseLine::None)
                .collect::<Vec<_>>()
        };
        assert_eq!(lines(false), [(1_500, PauseLine::Start), (900, PauseLine::Told), (300, PauseLine::Told), (0, PauseLine::End)]);
        let lines = lines(true);
        assert_eq!((lines.len(), lines[1]), (1_501, (1_499, PauseLine::Rewritten)));
    }

    #[test]
    fn formats_numbers() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(usd(0.0), "$0.0000");
        assert_eq!(usd(0.004_2), "$0.004200");
        assert_eq!(usd(1.5), "$1.5000");
    }

    #[test]
    fn writes_plain_text_reports() {
        let data = serde_json::json!({"timestamp": "now", "missingKeys": [{"key": "a"}], "nested": {"count": 2}, "none": []});
        assert_eq!(plain_text(&data, ""), "timestamp: now\nmissingKeys: 1 item\n  - {\"key\":\"a\"}\nnested:\n  count: 2\nnone: 0 items\n");
    }

    #[test]
    fn cuts_excerpts() {
        assert_eq!(excerpt("a\nb", 10), "\"a b\"");
        assert_eq!(excerpt("abcdef", 3), "\"abc…\"");
    }
}
