//! What became of each typed option: the status table and its line format.

use std::ffi::OsString;

use clap::{Arg, ArgAction, CommandFactory};

use crate::args::Cli;
use crate::compat;

/// What became of a typed option.
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    /// Applied as asked.
    Ok,
    /// Ignored; it affects only speed, logging or screen behaviour.
    Warning(&'static str),
    /// It would change which files are copied, deleted or modified.
    Error(&'static str),
}

const IGNORED: Status = Status::Warning("no longer supported, ignored");
const WRONG_FILES: Status =
    Status::Error("not supported on this system; the wrong files would be copied or changed");
const NO_SECURITY: Status = Status::Error("not supported");
const RENAMES: Status =
    Status::Error("not supported on this system; hiding a file would rename it");

/// The status of the clap argument `arg_id` on Windows or elsewhere.
/// `None` means the table has no entry, which a test forbids.
pub fn status_for(arg_id: &str, windows: bool) -> Option<Status> {
    let on_windows_or = |other: Status| if windows { Status::Ok } else { other };

    Some(match arg_id {
        "purge" | "move_files" | "consolidate" | "purge_permanently" | "max_purge_percent"
        | "ts_tolerance" | "verify" | "dirs_only" | "preprocess" | "include_files"
        | "include_dirs" | "exclude_files" | "exclude_dirs" | "copy_timestamps" | "copy_attrs"
        | "threads" | "retries" | "retry_interval" | "fatal_errors" | "wait_for_source"
        | "start_at" | "pre_command" | "pre_command_args" | "post_command"
        | "post_command_args" | "log_file" | "log_overwrite" | "no_log" | "dry_run" | "verbose"
        | "quiet" | "show_progress" | "error_log" | "log_source_path" | "log_dest_path"
        | "log_copied" | "log_purged_list" | "log_purged_count" | "log_purged_size"
        | "log_copied_count" | "log_copied_size" | "log_src_count" | "log_src_size"
        | "log_src_dirs" | "log_perf" | "log_elapsed" | "copy_if_size_same" | "copy_if_size_diff"
        | "copy_if_src_larger" | "copy_if_ts_same" | "copy_if_ts_diff" | "copy_if_src_newer"
        | "not_exists" | "exists_only" | "check_created" | "check_last_access"
        | "check_last_write" | "force_overwrite"
        | "include_after" | "include_before" | "exclude_after" | "exclude_before" | "set_date"
        | "collision" | "cancel_cleanup" | "allow_hooks" | "queue_depth" | "serialize_io" | "priority" => Status::Ok,

        // Unix has these two bits: no owner write permission, and a dot name.
        "copy_if_attrs_diff" | "include_readonly" | "include_hidden" | "include_dir_readonly"
        | "include_dir_hidden" | "exclude_readonly" | "exclude_hidden" | "exclude_dir_readonly"
        | "exclude_dir_hidden" | "set_readonly" | "clear_readonly" => Status::Ok,

        "search_threads" | "file_threads" => IGNORED,

        "block_size" => {
            if windows {
                IGNORED
            } else {
                Status::Ok
            }
        }
        "no_cache" => on_windows_or(IGNORED),

        "include_system"
        | "include_archive"
        | "include_compressed"
        | "include_not_indexed"
        | "include_encrypted"
        | "include_temporary"
        | "include_offline"
        | "include_dir_system"
        | "include_dir_archive"
        | "exclude_system"
        | "exclude_archive"
        | "exclude_compressed"
        | "exclude_not_indexed"
        | "exclude_encrypted"
        | "exclude_temporary"
        | "exclude_offline"
        | "exclude_dir_system"
        | "exclude_dir_archive"
        | "set_system"
        | "clear_system"
        | "set_archive"
        | "clear_archive"
        | "set_temporary"
        | "clear_temporary" => on_windows_or(WRONG_FILES),

        "set_hidden" | "clear_hidden" => on_windows_or(RENAMES),

        "copy_security"
        | "copy_security_dacl"
        | "copy_security_group"
        | "copy_security_owner"
        | "copy_security_sacl" => on_windows_or(NO_SECURITY),

        "security_same_skip" | "security_diff_copy" => NO_SECURITY,

        _ => return None,
    })
}

/// One report line: the status, the spelling typed, `long` for a legacy flag,
/// and the reason for a warning or error.
pub fn format_line(status: &Status, typed: &str, long: Option<&str>) -> String {
    let (word, reason) = match status {
        Status::Ok => ("ok", None),
        Status::Warning(reason) => ("warning", Some(reason)),
        Status::Error(reason) => ("error", Some(reason)),
    };

    let mut line = format!("{word:<8}{typed}");
    if let Some(long) = long {
        line.push_str(&format!(" ({long})"));
    }
    if let Some(reason) = reason {
        line.push_str(&format!(": {reason}"));
    }
    line
}

fn takes_value(arg: &Arg) -> bool {
    matches!(arg.get_action(), ArgAction::Set | ArgAction::Append)
}

/// Whether the token after `token` is the value of the option it names.
pub fn takes_next_value(command: &clap::Command, token: &str) -> bool {
    let named = named_by(command, token);
    let Some((last, _)) = named.last() else {
        return false;
    };
    // The value is attached in `--long=value` and in `-dvalue`.
    let attached = if token.starts_with("--") {
        token.contains('=')
    } else {
        token.len() > named.len() + 1
    };
    takes_value(last) && !attached
}

/// The arguments of `command` named by one command-line token, each with the
/// spelling typed. A cluster of short flags such as `-nP` names several.
pub fn named_by<'a>(command: &'a clap::Command, token: &str) -> Vec<(&'a Arg, String)> {
    if let Some(long) = token.strip_prefix("--") {
        let long = long.split('=').next().unwrap_or(long);
        return command
            .get_arguments()
            .find(|arg| arg.get_long() == Some(long))
            .map(|arg| (arg, format!("--{long}")))
            .into_iter()
            .collect();
    }

    let mut named = Vec::new();
    for short in token.strip_prefix('-').unwrap_or_default().chars() {
        let Some(arg) = command.get_arguments().find(|arg| arg.get_short() == Some(short)) else {
            break;
        };
        named.push((arg, format!("-{short}")));
        // What follows a flag that takes a value is the value.
        if takes_value(arg) {
            break;
        }
    }
    named
}

/// Lines for options given in modern syntax, in typed order. `command` is the
/// subcommand that accepted `args`. The raw arguments are read, not clap's
/// matches, because only they hold the spelling typed.
pub fn modern_lines(
    command: &clap::Command,
    args: &[OsString],
    windows: bool,
) -> Vec<(Status, String)> {
    args.iter()
        .map(|arg| arg.to_string_lossy())
        .take_while(|token| token != "--")
        .flat_map(|token| named_by(command, &token))
        // The destination is not an option.
        .filter(|(arg, _)| arg.get_id().as_str() != "destination")
        .filter_map(|(arg, typed)| {
            let status = status_for(arg.get_id().as_str(), windows)?;
            let line = format_line(&status, &typed, None);
            Some((status, line))
        })
        .collect()
}

/// Lines for the flags of a legacy command line, in typed order.
pub fn legacy_lines(typed: &[compat::Typed], windows: bool) -> Vec<(Status, String)> {
    let command = Cli::command();
    let mut lines = Vec::new();

    for flag in typed {
        let status = match (&flag.problem, flag.long) {
            (Some(problem), _) => Some(problem.clone()),
            (None, Some(long)) => named_by(&command, long)
                .first()
                .and_then(|(arg, _)| status_for(arg.get_id().as_str(), windows)),
            // A modern flag in a legacy command. An unknown one gets no line
            // here: clap rejects it with its own message.
            (None, None) if flag.token.starts_with('-') => {
                lines.extend(modern_lines(&command, &[OsString::from(&flag.token)], windows));
                continue;
            }
            // /QA and /L
            (None, None) => Some(Status::Ok),
        };
        if let Some(status) = status {
            let line = format_line(&status, &flag.token, flag.long);
            lines.push((status, line));
        }
    }
    lines
}

/// Turns the `ok` line of the option `long`, typed either way, into a warning.
/// For what only the whole command line can tell.
pub fn downgrade(lines: &mut [(Status, String)], long: &str, why: &'static str) {
    replace_ok(lines, long, Status::Warning(why));
}

/// Turns the `ok` line of the option `long` into `to`.
pub fn replace_ok(lines: &mut [(Status, String)], long: &str, to: Status) {
    for (status, line) in lines {
        let named = line.ends_with(&format!(" {long}")) || line.ends_with(&format!("({long})"));
        if *status == Status::Ok && named {
            let typed = line.trim_start_matches("ok").trim_start().to_owned();
            *status = to.clone();
            *line = format_line(status, &typed, None);
        }
    }
}

/// Prints to stderr; returns true if any line is an error.
pub fn print(lines: &[(Status, String)], quiet: bool) -> bool {
    for (status, line) in lines {
        if !(quiet && *status == Status::Ok) {
            eprintln!("{line}");
        }
    }
    lines.iter().any(|(status, _)| matches!(status, Status::Error(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_on_both(ids: &[&str], status: Status) {
        for id in ids {
            for windows in [true, false] {
                assert_eq!(
                    status_for(id, windows),
                    Some(status.clone()),
                    "{id} windows={windows}"
                );
            }
        }
    }

    #[test]
    fn hidden_cannot_be_set_off_windows_because_it_renames() {
        for id in ["set_hidden", "clear_hidden"] {
            assert_eq!(status_for(id, false), Some(RENAMES), "{id}");
        }
    }

    #[test]
    fn every_option_has_a_status() {
        let command = Cli::command();
        let ids: Vec<&str> = command
            .get_arguments()
            .filter(|arg| !arg.is_positional())
            .map(|arg| arg.get_id().as_str())
            .filter(|id| !["destination", "help", "version"].contains(id))
            .collect();
        assert!(!ids.is_empty());

        for id in ids {
            for windows in [true, false] {
                assert!(
                    status_for(id, windows).is_some(),
                    "no status for {id} windows={windows}"
                );
            }
        }
    }

    #[test]
    fn speed_options_warn() {
        assert_on_both(&["search_threads", "file_threads"], IGNORED);
        assert_on_both(
            &["priority", "queue_depth", "serialize_io", "log_file", "log_overwrite", "no_log"],
            Status::Ok,
        );
        assert_on_both(&["check_created", "check_last_access"], Status::Ok);
        assert_on_both(
            &[
                "error_log",
                "log_source_path",
                "log_dest_path",
                "log_copied",
                "log_purged_list",
                "log_purged_count",
                "log_purged_size",
                "log_copied_count",
                "log_copied_size",
                "log_src_count",
                "log_src_size",
                "log_src_dirs",
                "log_perf",
                "log_elapsed",
            ],
            Status::Ok,
        );
    }

    #[test]
    fn platform_statuses() {
        assert_eq!(status_for("block_size", true), Some(IGNORED));
        assert_eq!(status_for("block_size", false), Some(Status::Ok));
        assert_eq!(status_for("no_cache", true), Some(Status::Ok));
        assert_eq!(status_for("no_cache", false), Some(IGNORED));

        let attribute_error = Status::Error(
            "not supported on this system; the wrong files would be copied or changed",
        );
        // Unix has the read-only and hidden bits, but setting hidden would
        // rename the file.
        assert_on_both(
            &[
                "copy_if_attrs_diff",
                "include_readonly",
                "include_hidden",
                "include_dir_readonly",
                "include_dir_hidden",
                "exclude_readonly",
                "exclude_hidden",
                "exclude_dir_readonly",
                "exclude_dir_hidden",
                "set_readonly",
                "clear_readonly",
            ],
            Status::Ok,
        );
        for id in [
            "include_system",
            "include_archive",
            "include_compressed",
            "include_not_indexed",
            "include_encrypted",
            "include_temporary",
            "include_offline",
            "include_dir_system",
            "include_dir_archive",
            "exclude_system",
            "exclude_archive",
            "exclude_compressed",
            "exclude_not_indexed",
            "exclude_encrypted",
            "exclude_temporary",
            "exclude_offline",
            "exclude_dir_system",
            "exclude_dir_archive",
            "set_system",
            "clear_system",
            "set_archive",
            "clear_archive",
            "set_temporary",
            "clear_temporary",
        ] {
            assert_eq!(status_for(id, true), Some(Status::Ok), "{id}");
            assert_eq!(status_for(id, false), Some(attribute_error.clone()), "{id}");
        }

        for id in ["set_hidden", "clear_hidden"] {
            assert_eq!(status_for(id, true), Some(Status::Ok), "{id}");
        }

        let security_error = Status::Error("not supported");
        for id in [
            "copy_security",
            "copy_security_dacl",
            "copy_security_group",
            "copy_security_owner",
            "copy_security_sacl",
        ] {
            assert_eq!(status_for(id, true), Some(Status::Ok), "{id}");
            assert_eq!(status_for(id, false), Some(security_error.clone()), "{id}");
        }

        assert_on_both(&["copy_attrs"], Status::Ok);
        assert_on_both(
            &["security_same_skip", "security_diff_copy"],
            security_error,
        );
    }

    #[test]
    fn every_legacy_flag_gets_a_line() {
        let flags: Vec<compat::Typed> = compat::legacy_flags()
            .map(|(token, long)| compat::Typed {
                token: token.to_owned(),
                long: Some(long),
                problem: None,
            })
            .collect();
        for windows in [true, false] {
            assert_eq!(legacy_lines(&flags, windows).len(), flags.len());
        }
    }

    #[test]
    fn a_downgraded_option_turns_its_line_into_a_warning() {
        let mut lines = vec![
            (Status::Ok, "ok      /PP (--priority)".to_owned()),
            (Status::Ok, "ok      --priority".to_owned()),
            (Status::Ok, "ok      --purge".to_owned()),
        ];
        downgrade(&mut lines, "--priority", "why");
        let text: Vec<&str> = lines.iter().map(|(_, line)| line.as_str()).collect();
        assert_eq!(
            text,
            [
                "warning /PP (--priority): why",
                "warning --priority: why",
                "ok      --purge",
            ]
        );
        assert_eq!(lines[0].0, Status::Warning("why"));
    }

    #[test]
    fn line_format() {
        assert_eq!(
            format_line(&IGNORED, "/TS", Some("--search-threads")),
            "warning /TS (--search-threads): no longer supported, ignored"
        );
        assert_eq!(
            format_line(&Status::Ok, "/P", Some("--purge")),
            "ok      /P (--purge)"
        );
        assert_eq!(
            format_line(&Status::Error("not supported"), "--copy-security", None),
            "error   --copy-security: not supported"
        );
    }
}
