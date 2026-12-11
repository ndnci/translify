//! `translify upgrade`: replaces the binary with another release, the way it was installed.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use anyhow::{Context, bail};

use crate::report;

/// Where the releases are published.
const RELEASES: &str = "https://github.com/ndnci/translify/releases";
/// The file install.sh writes under its prefix, listing what it installed.
const MANIFEST: &str = "lib/translify/install-manifest.txt";

/// How this binary was installed, and so how it is replaced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installation {
    /// Through npm: npm replaces it. `global` when it is not the installation of the project
    /// the command runs in.
    Npm {
        /// Installed with `npm install --global`.
        global: bool,
    },
    /// By the release installer, below this prefix (the directory above `bin/`).
    Release {
        /// The prefix given to the installer.
        prefix: PathBuf,
    },
    /// Some other way, such as `cargo install` or a copied binary: left to the user.
    Other {
        /// The binary.
        exe: PathBuf,
    },
}

impl Installation {
    /// How the running binary was installed. `cwd` tells a project's own npm installation (in
    /// `node_modules` of `cwd` or of a directory above it) from a global one.
    pub fn detect(cwd: &Path) -> anyhow::Result<Installation> {
        // The npm launcher names its package: the binary it downloaded may be in the user cache.
        let exe = match std::env::var_os("TRANSLIFY_NPM_PACKAGE") {
            Some(package) => {
                let package = PathBuf::from(package);
                fs::canonicalize(&package).unwrap_or(package).join("bin").join("translify")
            }
            None => std::env::current_exe().context("cannot find the translify binary")?,
        };
        let exe = fs::canonicalize(&exe).unwrap_or(exe);
        let cwd = fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
        Self::of(&exe, &cwd, |prefix| cfg!(windows) || prefix.join(MANIFEST).is_file())
    }

    /// How the binary at `exe` was installed, seen from `cwd`; both are canonical paths.
    /// `installed` tells whether the release installer installed into a prefix: install.sh
    /// leaves its manifest there; install.ps1 has none and is assumed on Windows.
    pub fn of(exe: &Path, cwd: &Path, installed: impl Fn(&Path) -> bool) -> anyhow::Result<Installation> {
        if let Some(modules) = exe.ancestors().find(|dir| dir.file_name().is_some_and(|name| name == "node_modules")) {
            let global = modules.parent().is_none_or(|owner| !cwd.starts_with(owner));
            return Ok(Installation::Npm { global });
        }
        let prefix = exe.parent().and_then(Path::parent).context("cannot find where translify is installed")?;
        if !installed(prefix) {
            return Ok(Installation::Other { exe: exe.to_path_buf() });
        }
        Ok(Installation::Release { prefix: prefix.to_path_buf() })
    }
}

/// The npm command that installs `version` (default: the latest).
pub fn npm_command(global: bool, version: Option<&str>) -> String {
    let flag = if global { "--global" } else { "--save-dev" };
    let version = version.map_or("latest", |version| version.trim_start_matches('v'));
    format!("npm install {flag} @ndnci/translify@{version}")
}

/// Replaces the binary with the latest release, or with `version`: reruns the release installer
/// for the same prefix, or prints the npm command for an npm installation.
pub fn upgrade(cwd: &Path, version: Option<&str>) -> anyhow::Result<ExitCode> {
    let prefix = match Installation::detect(cwd)? {
        Installation::Npm { global } => {
            report::info(format!("translify was installed with npm: run `{}`", npm_command(global, version)));
            return Ok(ExitCode::SUCCESS);
        }
        Installation::Release { prefix } => prefix,
        Installation::Other { exe } => {
            report::info(format!(
                "{} was not installed by the Translify installer: update it the way it was installed, or install the latest release with\n  curl -fsSL {RELEASES}/latest/download/install.sh | sh",
                exe.display()
            ));
            return Ok(ExitCode::SUCCESS);
        }
    };
    let release = version.map_or_else(
        || format!("{RELEASES}/latest/download"),
        |version| format!("{RELEASES}/download/v{}", version.trim_start_matches('v')),
    );
    let status = if cfg!(windows) {
        let mut command = Command::new("powershell");
        command.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &format!("irm {release}/install.ps1 | iex")]);
        command.env("TRANSLIFY_PREFIX", &prefix);
        if let Some(version) = version {
            command.env("TRANSLIFY_VERSION", version);
        }
        command.status().context("cannot run PowerShell")?
    } else {
        // Downloaded first: `curl | sh` would run an empty script, and succeed, when the
        // download fails.
        let mut script = String::from(
            "script=$(mktemp) && trap 'rm -f \"$script\"' EXIT && curl -fsSL \"$TRANSLIFY_INSTALLER\" -o \"$script\" && sh \"$script\" --prefix \"$TRANSLIFY_PREFIX\"",
        );
        if version.is_some() {
            script.push_str(" --version \"$TRANSLIFY_VERSION\"");
        }
        let mut command = Command::new("sh");
        command.args(["-c", &script]).env("TRANSLIFY_PREFIX", &prefix).env("TRANSLIFY_INSTALLER", format!("{release}/install.sh"));
        if let Some(version) = version {
            command.env("TRANSLIFY_VERSION", version);
        }
        command.status().context("cannot run sh")?
    };
    if !status.success() {
        bail!("the installer failed ({status})");
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_installation_is_replaced_in_its_prefix() {
        let exe = Path::new("/home/ada/.local/bin/translify");
        let installation = Installation::of(exe, Path::new("/work/app"), |_| true);
        assert_eq!(installation.ok(), Some(Installation::Release { prefix: PathBuf::from("/home/ada/.local") }));
        // Without the installer's manifest, such as after `cargo install`, nothing is replaced.
        let installation = Installation::of(Path::new("/home/ada/.cargo/bin/translify"), Path::new("/work/app"), |_| false);
        assert_eq!(installation.ok(), Some(Installation::Other { exe: PathBuf::from("/home/ada/.cargo/bin/translify") }));
    }

    #[test]
    fn a_project_installation_is_told_from_a_global_one() {
        let exe = Path::new("/work/app/node_modules/@ndnci/translify/vendor/translify");
        assert_eq!(Installation::of(exe, Path::new("/work/app/src"), |_| true).ok(), Some(Installation::Npm { global: false }));
        assert_eq!(Installation::of(exe, Path::new("/work/other"), |_| true).ok(), Some(Installation::Npm { global: true }));
        let global = Path::new("/usr/lib/node_modules/@ndnci/translify/bin/translify");
        assert_eq!(Installation::of(global, Path::new("/work/app"), |_| true).ok(), Some(Installation::Npm { global: true }));
    }

    #[test]
    fn the_npm_command_names_the_version() {
        assert_eq!(npm_command(true, None), "npm install --global @ndnci/translify@latest");
        assert_eq!(npm_command(false, Some("v2.1.0")), "npm install --save-dev @ndnci/translify@2.1.0");
    }
}
