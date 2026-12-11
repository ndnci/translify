//! `translify`: checks, fixes, translates and reviews the translations of a project.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use translify_cli::{report, setup};

#[derive(Debug, Parser)]
#[command(name = "translify", version, about = "Checks, fixes, translates and reviews the translations of a project", max_term_width = 100)]
struct Cli {
    /// The project's directory (default: the current one; the nearest project upwards is used).
    #[arg(long, global = true, value_name = "DIR", visible_alias = "dir")]
    cwd: Option<PathBuf>,
    /// The configuration file (default: .translify/config.yml of the project).
    #[arg(short, long, global = true, value_name = "FILE")]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Creates .translify/config.yml, and messages/en.json when there are no catalogs yet.
    Init {
        /// Replace an existing configuration.
        #[arg(long)]
        force: bool,
    },
    /// Converts a Translify 1 configuration (translify.config.*) to .translify/config.yml.
    Migrate {
        /// Every Translify 1 project below DIR (default: the current directory).
        #[arg(long, value_name = "DIR", num_args = 0..=1, default_missing_value = ".")]
        all: Option<PathBuf>,
        /// Show the new configuration without writing it.
        #[arg(long)]
        dry_run: bool,
    },
    /// Checks the configuration and shows its main settings.
    CheckConfig,
    /// Prints the JSON Schema of .translify/config.yml, or writes it to a file.
    Schema {
        /// The file to write.
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let start = match cli.cwd.clone().map_or_else(std::env::current_dir, Ok) {
        Ok(start) => start,
        Err(error) => {
            report::error(format!("cannot read the current directory: {error}"));
            return ExitCode::from(2);
        }
    };
    let result = match cli.command {
        Command::Init { force } => setup::init(&start, force),
        Command::Migrate { all, dry_run } => match all {
            Some(dir) => setup::migrate(&start.join(dir), true, dry_run),
            None => setup::migrate(&start, false, dry_run),
        },
        Command::CheckConfig => setup::check_config(&start, cli.config.as_deref()),
        Command::Schema { out } => setup::schema(out.as_deref()),
    };
    result.unwrap_or_else(|error| {
        report::error(format!("{error:#}"));
        ExitCode::from(2)
    })
}
