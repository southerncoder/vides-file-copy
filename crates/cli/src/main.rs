use anyhow::Result;
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};

mod args;
mod compat;
mod init;
mod profile;
mod report;

/// VidesCopy — high-performance parallel file copy utility.
#[derive(Debug, Parser)]
#[command(name = "videscopy", version, about, long_about = None)]
struct App {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Copy files from source(s) to destination.
    Copy {
        #[command(flatten)]
        opts: args::Cli,
    },

    /// Profile management.
    Profile {
        #[command(subcommand)]
        action: ProfileAction,
    },
}

// `Save` carries every copy option; one value exists per run.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Subcommand)]
enum ProfileAction {
    /// Save the current options as a named profile.
    Save {
        /// Profile name.
        name: String,
        #[command(flatten)]
        opts: args::Cli,
    },
    /// Run a saved profile.
    Run {
        /// Profile name.
        name: String,
        /// Run the commands the profile carries before and after copying.
        #[arg(long = "allow-hooks")]
        allow_hooks: bool,
    },
    /// List all saved profiles.
    List,
    /// Show a profile's configuration.
    Show {
        /// Profile name.
        name: String,
    },
    /// Delete a saved profile.
    Delete {
        /// Profile name.
        name: String,
    },
}

fn run_copy(cli: args::Cli) -> Result<()> {
    let verbose = cli.verbose;
    let quiet = cli.quiet;
    let show_progress = cli.show_progress;
    let preprocess = cli.preprocess;
    init::setup_tracing(verbose, quiet);

    let config = cli.into_job_config()?;
    // Each typed option already has its own line.
    let engine = videscopy_engine::engine::CopyEngine::new(config.into_arc())
        .without_ignored_setting_warnings();

    let result = if show_progress {
        run_with_progress(engine, preprocess)?
    } else {
        engine.run()?
    };

    if !quiet {
        eprintln!(
            "Done: {} copied, {} skipped, {} failed, {} purged, {} bytes",
            result.files_copied,
            result.files_skipped,
            result.files_failed,
            result.files_purged,
            result.bytes_copied,
        );

        if let Some(ref v) = result.verify {
            eprintln!(
                "Verify: {}/{} passed, {} failed",
                v.files_passed, v.files_verified, v.files_failed
            );
            for m in &v.mismatches {
                eprintln!(
                    "  MISMATCH {} -> {}: {}",
                    m.source.display(),
                    m.destination.display(),
                    m.detail
                );
            }
        }
    }

    if !result.is_success() {
        std::process::exit(1);
    }
    Ok(())
}

/// Run the engine in a background thread and poll its progress counter,
/// printing a live one-line bar to stderr approximately 4 times per second.
fn run_with_progress(
    engine: videscopy_engine::engine::CopyEngine,
    preprocess: bool,
) -> Result<videscopy_engine::EngineResult> {
    use std::time::Duration;

    let progress = engine.progress();
    let handle = std::thread::spawn(move || engine.run());

    loop {
        let files_copied  = progress.files_copied();
        let files_planned = progress.files_planned();
        let bytes_copied  = progress.bytes_copied();
        let bytes_planned = progress.bytes_planned();

        let line = if preprocess && files_planned > 0 {
            let pct = (files_copied * 100 / files_planned) as usize;
            let filled = pct * 20 / 100;
            let bar: String = "█".repeat(filled) + &"░".repeat(20 - filled);
            format!(
                "\r  [{}] {}/{} ({:3}%)  {} / {}   ",
                bar,
                files_copied,
                files_planned,
                pct,
                fmt_bytes(bytes_copied),
                fmt_bytes(bytes_planned),
            )
        } else {
            format!(
                "\r  {} files  {}   ",
                files_copied,
                fmt_bytes(bytes_copied),
            )
        };
        eprint!("{}", line);

        if handle.is_finished() {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }

    // Clear the progress line so the summary prints cleanly.
    eprint!("\r{}\r", " ".repeat(80));

    handle
        .join()
        .map_err(|_| anyhow::anyhow!("engine thread panicked"))?
}

fn fmt_bytes(bytes: u64) -> String {
    const KB: u64 = 1_024;
    const MB: u64 = 1_024 * KB;
    const GB: u64 = 1_024 * MB;
    match bytes {
        b if b < KB => format!("{} B", b),
        b if b < MB => format!("{:.1} KB", b as f64 / KB as f64),
        b if b < GB => format!("{:.1} MB", b as f64 / MB as f64),
        b           => format!("{:.2} GB", b as f64 / GB as f64),
    }
}

/// Option lines for the subcommand that accepted `args`.
fn modern_lines(
    matches: &clap::ArgMatches,
    args: &[std::ffi::OsString],
) -> Vec<(report::Status, String)> {
    let mut command = &App::command();
    let mut matches = matches;
    while let Some((name, sub_matches)) = matches.subcommand() {
        let Some(sub_command) = command.find_subcommand(name) else {
            break;
        };
        command = sub_command;
        matches = sub_matches;
    }
    report::modern_lines(command, args, cfg!(windows))
}

/// The argument parser, with switches that may be given more than once, as
/// old command lines do (`/T /W`).
fn command() -> clap::Command {
    fn repeatable(command: clap::Command) -> clap::Command {
        command.mut_args(|arg| {
            if matches!(arg.get_action(), clap::ArgAction::SetTrue) {
                let id = arg.get_id().clone();
                arg.overrides_with(id)
            } else {
                arg
            }
        })
    }
    App::command()
        .mut_subcommand("copy", repeatable)
        .mut_subcommand("profile", |profile| profile.mut_subcommand("save", repeatable))
}

fn main() -> Result<()> {
    // Parsing this many options overflows the 1 MiB main thread of a Windows
    // debug build, so the work runs on a thread with a larger stack.
    let worker = std::thread::Builder::new().stack_size(8 << 20).spawn(cli)?;
    worker.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

fn cli() -> Result<()> {
    let raw_args: Vec<std::ffi::OsString> = std::env::args_os().collect();

    // #6.61 — Legacy compatibility mode: detect flat-flag invocations that
    // predate the modern subcommand structure and translate them on the fly.
    let translated;
    let (effective_args, legacy): (&[std::ffi::OsString], _) = if compat::is_legacy(&raw_args) {
        eprintln!(
            "DEPRECATION: legacy RichCopy flag syntax detected. \
             Please migrate to: videscopy copy <SOURCE> --destination <DEST> [OPTIONS]\n"
        );
        translated = compat::translate(&raw_args).map_err(|e| anyhow::anyhow!(e))?;
        (&translated.args, Some(&translated.typed))
    } else {
        (&raw_args, None)
    };
    let legacy = legacy.map(|typed| report::legacy_lines(typed, cfg!(windows)));

    let matches = match command().try_get_matches_from(effective_args) {
        Ok(matches) => matches,
        Err(error) => {
            // The parser never saw the refused legacy flags, so name them first.
            let mut refused = legacy.unwrap_or_default();
            refused.retain(|(status, _)| matches!(status, report::Status::Error(_)));
            // --help and --version exit 0, which would hide an error line.
            if report::print(&refused, false) && error.exit_code() == 0 {
                error.print()?;
                std::process::exit(1);
            }
            error.exit();
        }
    };
    let app = App::from_arg_matches(&matches)?;

    // Every typed option is reported before anything runs.
    let mut lines = legacy.unwrap_or_else(|| modern_lines(&matches, effective_args));
    // The copy options typed for this command; `profile run` takes none.
    let options = match &app.command {
        Command::Copy { opts } => Some(opts),
        Command::Profile {
            action: ProfileAction::Save { opts, .. },
        } => Some(opts),
        Command::Profile { .. } => None,
    };
    if let Some(opts) = options {
        if let Err(why) = videscopy_fs_adapter::priority::probe_priority(&opts.priority) {
            report::downgrade(&mut lines, "--priority", why);
        }
        if !(opts.copy_if_ts_same || opts.copy_if_ts_diff || opts.copy_if_src_newer) {
            for long in ["--check-created", "--check-last-access", "--check-last-write"] {
                report::downgrade(&mut lines, long, "has no effect without /TSS, /TSD or /TSU");
            }
        }
        if opts.not_exists {
            // Only missing files are copied, so there is nothing to compare.
            for long in [
                "--copy-if-ts-same", "--copy-if-ts-diff", "--copy-if-src-newer",
                "--check-created", "--check-last-access", "--check-last-write",
                "--copy-if-size-same", "--copy-if-size-diff", "--copy-if-src-larger",
                "--copy-if-attrs-diff",
            ] {
                report::downgrade(&mut lines, long, "has no effect with /NE");
            }
        }
        let security_parts = opts.copy_security_dacl
            || opts.copy_security_group
            || opts.copy_security_owner
            || opts.copy_security_sacl;
        if opts.copy_security && !security_parts {
            report::replace_ok(
                &mut lines,
                "--copy-security",
                report::Status::Error("needs /CSD, /CSG, /CSO or /CSS"),
            );
        }
        if opts.log_file.is_none() {
            for long in [
                "--error-log", "--log-source-path", "--log-dest-path", "--log-copied",
                "--log-purged-list", "--log-purged-count", "--log-purged-size",
                "--log-copied-count", "--log-copied-size", "--log-src-count", "--log-src-size",
                "--log-src-dirs", "--log-perf", "--log-elapsed",
            ] {
                report::downgrade(&mut lines, long, "has no effect without /QP");
            }
        }
    }
    if report::print(&lines, options.is_some_and(|opts| opts.quiet)) {
        std::process::exit(1);
    }

    match app.command {
        Command::Copy { opts } => {
            run_copy(opts)?;
        }
        Command::Profile { action } => match action {
            ProfileAction::Save { name, opts } => {
                let config = opts.into_job_config()?;
                profile::save(&name, &config)?;
            }
            ProfileAction::Run { name, allow_hooks } => {
                init::setup_tracing(false, false);
                let config = profile::load(&name)?;
                let hooks = config.hook_commands();
                if !allow_hooks && !config.dry_run && !hooks.is_empty() {
                    anyhow::bail!(
                        "profile '{name}' runs commands; review them and add --allow-hooks:\n  {}",
                        hooks.join("\n  ")
                    );
                }
                let engine = videscopy_engine::engine::CopyEngine::new(config.into_arc());
                let result = engine.run()?;
                eprintln!(
                    "Done: {} copied, {} skipped, {} failed, {} purged, {} bytes",
                    result.files_copied,
                    result.files_skipped,
                    result.files_failed,
                    result.files_purged,
                    result.bytes_copied,
                );
                if !result.is_success() {
                    std::process::exit(1);
                }
            }
            ProfileAction::List => {
                let names = profile::list()?;
                if names.is_empty() {
                    println!("No saved profiles.");
                } else {
                    for name in &names {
                        println!("{name}");
                    }
                }
            }
            ProfileAction::Show { name } => {
                profile::show(&name)?;
            }
            ProfileAction::Delete { name } => {
                profile::delete(&name)?;
            }
        },
    }

    Ok(())
}

