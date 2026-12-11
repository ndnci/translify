//! `translify`: checks, fixes, translates and reviews the translations of a project.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use translify_cli::checks::CheckArgs;
use translify_cli::fixes::{AddLanguagesArgs, AddMissingArgs, AuditFixArgs, HardcodedFixArgs, OptimizeArgs, SplitArgs};
use translify_cli::review::ReviewArgs;
use translify_cli::translate::TranslateArgs;
use translify_cli::{checks, fixes, project, report, review, setup, studio, translate, ui, upgrade};

#[derive(Debug, Parser)]
#[command(name = "translify", version, about = "Checks, fixes, translates and reviews the translations of a project", max_term_width = 100)]
struct Cli {
    /// The project's directory (default: the current one; the nearest project upwards is used).
    #[arg(long, global = true, value_name = "DIR", visible_alias = "dir")]
    cwd: Option<PathBuf>,
    /// The configuration file (default: .translify/config.yml of the project).
    #[arg(short, long, global = true, value_name = "FILE")]
    config: Option<PathBuf>,
    /// List every item, key and file instead of the first ones.
    #[arg(short, long, global = true)]
    verbose: bool,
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
    /// Keys used in the code and missing from a language.
    CheckMissing(CheckArgs),
    /// Keys defined in the catalogs and used nowhere in the code.
    CheckUnused(CheckArgs),
    /// Values shared by several keys, and keys declared twice in one file.
    CheckDuplicates(CheckArgs),
    /// Keys that some languages have and others lack.
    CheckConsistency(CheckArgs),
    /// Text shown to users and left hardcoded in the source files.
    CheckHardcoded(CheckArgs),
    /// Runs every check in one pass.
    Audit(CheckArgs),
    /// Adds the keys used in the code to the languages that lack them.
    AddMissing(AddMissingArgs),
    /// Creates the catalogs of new languages from the default language's.
    AddLanguages(AddLanguagesArgs),
    /// Splits catalogs into one file per group of keys.
    SplitTranslations(SplitArgs),
    /// Fixes what needs no judgment: missing keys, locale gaps, unused keys, duplicate keys.
    AuditFix(AuditFixArgs),
    /// Replaces hardcoded text with translation calls and adds the keys to the catalogs.
    HardcodedFix(HardcodedFixArgs),
    /// Sorts the keys of the catalogs and counts their empty values.
    Optimize(OptimizeArgs),
    /// Translates the missing keys with the AI model of the configuration.
    Translate(TranslateArgs),
    /// Has the AI model score the existing translations and suggest better ones.
    Review(ReviewArgs),
    /// Opens the studio in the browser: browse and edit every catalog side by side.
    Studio {
        /// The port to listen on, on 127.0.0.1 (default: 4983; 0 picks a free one).
        #[arg(short, long)]
        port: Option<u16>,
        /// Do not open the browser.
        #[arg(long)]
        no_open: bool,
    },
    /// Opens the project in the desktop application, or its list of projects outside one.
    Ui,
    /// Installs the latest release, or VERSION, the way translify was installed.
    Upgrade {
        /// The version to install, such as 2.0.1; defaults to the latest.
        #[arg(value_name = "VERSION")]
        release: Option<String>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let start = match cli.cwd.clone().map_or_else(std::env::current_dir, Ok).and_then(std::path::absolute) {
        Ok(start) => start,
        Err(error) => {
            report::error(format!("cannot read the current directory: {error}"));
            return ExitCode::from(2);
        }
    };
    let config = cli.config.as_deref();
    let verbose = cli.verbose;
    let result = match &cli.command {
        Command::Init { force } => setup::init(&start, *force),
        Command::Migrate { all, dry_run } => match all {
            Some(dir) => setup::migrate(&start.join(dir), true, *dry_run),
            None => setup::migrate(&start, false, *dry_run),
        },
        Command::CheckConfig => setup::check_config(&start, config),
        Command::Schema { out } => setup::schema(out.as_deref()),
        Command::CheckMissing(args) => checks::missing(&start, config, args),
        Command::CheckUnused(args) => checks::unused(&start, config, args),
        Command::CheckDuplicates(args) => checks::duplicates(&start, config, args),
        Command::CheckConsistency(args) => checks::consistency(&start, config, args),
        Command::CheckHardcoded(args) => checks::hardcoded(&start, config, args),
        Command::Audit(args) => checks::audit(&start, config, args, verbose),
        Command::AddMissing(args) => fixes::add_missing(&start, config, args, verbose),
        Command::AddLanguages(args) => fixes::add_languages(&start, config, args),
        Command::SplitTranslations(args) => fixes::split_translations(&start, config, args, verbose),
        Command::AuditFix(args) => fixes::audit_fix(&start, config, args),
        Command::HardcodedFix(args) => fixes::hardcoded_fix(&start, config, args, verbose),
        Command::Optimize(args) => fixes::optimize(&start, config, args, verbose),
        Command::Translate(args) => translate::translate(&start, config, args),
        Command::Review(args) => review::review(&start, config, args, verbose),
        Command::Studio { port, no_open } => {
            project::open(&start, config).and_then(|project| studio::serve(&project, studio::StudioOptions { port: *port, open: !no_open }))
        }
        Command::Ui => ui::open(&start),
        Command::Upgrade { release } => upgrade::upgrade(&start, release.as_deref()),
    };
    result.unwrap_or_else(|error| {
        report::error(format!("{error:#}"));
        ExitCode::from(2)
    })
}
