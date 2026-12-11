//! `translify ui`: starts the desktop application, `translify-desktop`.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use anyhow::{Context, bail};

/// The desktop application's program name, without the platform's extension.
const PROGRAM: &str = "translify-desktop";

/// The desktop application: installed next to this binary, or on `PATH`.
fn program() -> Option<PathBuf> {
    let file = format!("{PROGRAM}{}", std::env::consts::EXE_SUFFIX);
    let beside = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|dir| dir.join(&file))).filter(|path| path.is_file());
    beside.or_else(|| {
        std::env::var_os("PATH").and_then(|paths| std::env::split_paths(&paths).map(|dir| dir.join(&file)).find(|path| path.is_file()))
    })
}

/// Starts the desktop application on the project of `start` (the nearest one upwards, a
/// Translify 1 project included), or on its list of projects outside one, and returns without
/// waiting for it.
pub fn open(start: &Path) -> anyhow::Result<ExitCode> {
    let Some(program) = program() else {
        let install = if cfg!(windows) {
            "$env:TRANSLIFY_DESKTOP=1; irm https://github.com/ndnci/translify/releases/latest/download/install.ps1 | iex"
        } else {
            "curl -fsSL https://github.com/ndnci/translify/releases/latest/download/install.sh | sh -s -- --desktop"
        };
        bail!("the desktop application is not installed: install it with `{install}`");
    };
    let root = translify_config::find_root(start).or_else(|| translify_config::legacy::find_root(start));
    let mut command = Command::new(&program);
    if let Some(root) = root {
        command.arg(root);
    }
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command.spawn().with_context(|| format!("cannot start {}", program.display()))?;
    Ok(ExitCode::SUCCESS)
}
