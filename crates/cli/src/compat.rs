//! Legacy RichCopy compatibility mode (#6.61).
//!
//! Translates the original flat-flag invocation style:
//!   `richcopy <source> <destination> /P /M /CT /TD 4 ...`
//!
//! into the modern subcommand form:
//!   `richcopy copy <source> --destination <destination> --purge --move
//!               --copy-timestamps --threads 4 ...`
//!
//! Detection heuristic: no recognized subcommand appears as the first
//! non-option argument.  When detected a deprecation notice is printed to
//! stderr so users know to migrate.

use std::ffi::OsString;

use clap::CommandFactory;

use crate::args::Cli;
use crate::report::{self, Status};

/// A flag as typed in a legacy command line.
#[derive(Debug, PartialEq)]
pub struct Typed {
    /// The spelling typed.
    pub token: String,
    /// The modern flag it stands for, when it is a legacy flag that has one.
    pub long: Option<&'static str>,
    /// Set when the flag's status does not come from the status table.
    pub problem: Option<Status>,
}

/// The result of translating a legacy command line.
#[derive(Debug)]
pub struct Translated {
    /// Arguments in the modern subcommand form.
    pub args: Vec<OsString>,
    /// Every flag, in typed order.
    pub typed: Vec<Typed>,
}

/// Flags with no modern counterpart: `/CNF` (ignored), `/L` (written before `/SD`, which does the work) and `/QA`
/// (append to the log, which is the default).
const UNTRANSLATED: &[&str] = &["/CNF", "/L", "/QA"];

const ATTRIBUTE: &str = "setting or clearing this attribute is not supported";
const FOLDERS: &str =
    "filtering folders by this attribute is not supported; the wrong folders would be copied";

/// Flags of the original tool that were never built:
/// `(legacy_flag, takes_a_value, why)`.
const REFUSED: &[(&str, bool, &str)] = &[
    ("/+C", false, ATTRIBUTE),
    ("/+I", false, ATTRIBUTE),
    ("/+O", false, ATTRIBUTE),
    ("/-C", false, ATTRIBUTE),
    ("/-I", false, ATTRIBUTE),
    ("/-O", false, ATTRIBUTE),
    ("/IDC", false, FOLDERS),
    ("/IDI", false, FOLDERS),
    ("/IDE", false, FOLDERS),
    ("/IDT", false, FOLDERS),
    ("/IDO", false, FOLDERS),
    ("/EDC", false, FOLDERS),
    ("/EDI", false, FOLDERS),
    ("/EDE", false, FOLDERS),
    ("/EDT", false, FOLDERS),
    ("/EDO", false, FOLDERS),
    ("/EA", true, "FTP is not supported"),
    ("/EP", true, "FTP is not supported"),
    ("/PF", true, "profile files are no longer supported; use `profile run <name>`"),
];

/// Recognized first-level subcommands — anything NOT in this list triggers
/// legacy-mode detection.
const SUBCOMMANDS: &[&str] = &["copy", "profile", "help", "--help", "-h",
                                "--version", "-V"];

/// Flag translations that consume an additional value (the next token).
/// Format: `(legacy_flag, modern_flag)`.  The value is passed through verbatim.
const VALUE_FLAGS: &[(&str, &str)] = &[
    ("/TD",   "--threads"),
    ("/TP",   "--file-threads"),
    ("/FC",   "--block-size"),
    ("/TS",   "--search-threads"),
    ("/SC",   "--queue-depth"),
    ("/PP",   "--priority"),
    ("/R",    "--retries"),
    ("/RI",   "--retry-interval"),
    ("/TM",   "--start-at"),
    ("/XG",   "--pre-command"),
    ("/XA",   "--post-command"),
    ("/QP",   "--log-file"),
    ("/SD",   "--set-date"),
    ("/FIF",  "--include-files"),
    ("/FID",  "--include-dirs"),
    ("/FEF",  "--exclude-files"),
    ("/FED",  "--exclude-dirs"),
    // Log field: /UE takes no value in legacy mode — treated as boolean below
];

/// Flag translations for boolean (no-value) flags.
/// Format: `(legacy_flag, modern_flag)`.
const BOOL_FLAGS: &[(&str, &str)] = &[
    ("/P",    "--purge"),
    ("/M",    "--move"),
    ("/C",    "--consolidate"),
    ("/V",    "--verify"),
    ("/NONE", "--dirs-only"),
    ("/PRP",  "--preprocess"),
    ("/NC",   "--no-cache"),
    ("/SZ",   "--serialize-io"),
    ("/QO",   "--log-overwrite"),
    ("/QN",   "--no-log"),
    ("/W",    "--wait-for-source"),
    ("/T",    "--wait-for-source"), // /T on its own just enables delayed start; treated as wait
    ("/CT",   "--copy-timestamps"),
    ("/CA",   "--copy-attrs"),
    ("/CSA",  "--copy-security"),
    ("/CSD",  "--copy-security-dacl"),
    ("/CSG",  "--copy-security-group"),
    ("/CSO",  "--copy-security-owner"),
    ("/CSS",  "--copy-security-sacl"),
    ("/FSS",  "--copy-if-size-same"),
    ("/FSD",  "--copy-if-size-diff"),
    ("/FAS",  "--copy-if-src-larger"),
    ("/FAD",  "--copy-if-attrs-diff"),
    ("/TSS",  "--copy-if-ts-same"),
    ("/TSD",  "--copy-if-ts-diff"),
    ("/TSU",  "--copy-if-src-newer"),
    ("/CCD",  "--check-created"),
    ("/CLA",  "--check-last-access"),
    ("/CLW",  "--check-last-write"),
    ("/NE",   "--not-exists"),
    ("/II",   "--exists-only"),
    ("/O",    "--force-overwrite"),
    ("/ALWS", "--force-overwrite"),
    ("/CSSD", "--security-same-skip"),
    ("/CDSD", "--security-diff-copy"),
    ("/IFR",  "--include-readonly"),
    ("/IFH",  "--include-hidden"),
    ("/IFS",  "--include-system"),
    ("/IFA",  "--include-archive"),
    ("/IFC",  "--include-compressed"),
    ("/IFI",  "--include-not-indexed"),
    ("/IFE",  "--include-encrypted"),
    ("/IFT",  "--include-temporary"),
    ("/IFO",  "--include-offline"),
    ("/IDR",  "--include-dir-readonly"),
    ("/IDH",  "--include-dir-hidden"),
    ("/IDS",  "--include-dir-system"),
    ("/IDA",  "--include-dir-archive"),
    ("/EFR",  "--exclude-readonly"),
    ("/EFH",  "--exclude-hidden"),
    ("/EFS",  "--exclude-system"),
    ("/EFA",  "--exclude-archive"),
    ("/EFC",  "--exclude-compressed"),
    ("/EFI",  "--exclude-not-indexed"),
    ("/EFE",  "--exclude-encrypted"),
    ("/EFT",  "--exclude-temporary"),
    ("/EFO",  "--exclude-offline"),
    ("/EDR",  "--exclude-dir-readonly"),
    ("/EDH",  "--exclude-dir-hidden"),
    ("/EDS",  "--exclude-dir-system"),
    ("/EDA",  "--exclude-dir-archive"),
    ("/US",   "--log-source-path"),
    ("/UD",   "--log-dest-path"),
    ("/UC",   "--log-copied"),
    ("/UPF",  "--log-purged-list"),
    ("/UPC",  "--log-purged-count"),
    ("/UPS",  "--log-purged-size"),
    ("/UFC",  "--log-copied-count"),
    ("/UCS",  "--log-copied-size"),
    ("/USC",  "--log-src-count"),
    ("/USS",  "--log-src-size"),
    ("/USD",  "--log-src-dirs"),
    ("/UPR",  "--log-perf"),
    ("/UET",  "--log-elapsed"),
    ("/UE",   "--error-log"),
    // Set-attribute group
    ("/+R",   "--set-readonly"),
    ("/+H",   "--set-hidden"),
    ("/+S",   "--set-system"),
    ("/+A",   "--set-archive"),
    ("/+T",   "--set-temporary"),
    ("/-R",   "--clear-readonly"),
    ("/-H",   "--clear-hidden"),
    ("/-S",   "--clear-system"),
    ("/-A",   "--clear-archive"),
    ("/-T",   "--clear-temporary"),
];

/// Every translated flag with its modern spelling.
#[cfg(test)]
pub fn legacy_flags() -> impl Iterator<Item = (&'static str, &'static str)> {
    VALUE_FLAGS.iter().chain(BOOL_FLAGS).copied()
}

/// Returns `true` when `args` look like a legacy invocation.
///
/// Heuristic: the first non-binary-name argument exists and is NOT a recognized
/// subcommand (and does not start with `--`).
pub fn is_legacy(args: &[OsString]) -> bool {
    // args[0] is the binary name; skip it.
    let first = args.get(1).and_then(|a| a.to_str());
    match first {
        None => false,
        Some(s) => !SUBCOMMANDS.contains(&s),
    }
}

/// Whether `token` is a flag, and so cannot be the value of the flag before it.
/// A lone leading `/` is not enough: Unix paths start with one.
fn is_flag(command: &clap::Command, token: &OsString) -> bool {
    let token = token.to_string_lossy();
    // `-h` and `-V` are clap's own and are not listed among the arguments.
    token.starts_with("--")
        || token == "-h"
        || token == "-V"
        || !report::named_by(command, &token).is_empty()
        || UNTRANSLATED
            .iter()
            .copied()
            .chain(VALUE_FLAGS.iter().chain(BOOL_FLAGS).map(|&(legacy, _)| legacy))
            .chain(REFUSED.iter().map(|&(legacy, _, _)| legacy))
            .any(|legacy| token.eq_ignore_ascii_case(legacy))
}

fn lookup(table: &[(&str, &'static str)], token: &str) -> Option<&'static str> {
    table
        .iter()
        .find(|(legacy, _)| token.eq_ignore_ascii_case(legacy))
        .map(|&(_, modern)| modern)
}

/// Translate legacy-style `args` into the modern subcommand form.
///
/// A flag that cannot be honoured is left out of the arguments and recorded
/// with its `problem`; the caller reports it.  The caller must also print the
/// deprecation notice.
///
/// # Errors
/// Returns `Err` if the first two positional arguments are missing (source
/// and destination are both required in legacy mode).
pub fn translate(args: &[OsString]) -> Result<Translated, String> {
    // args[0] = binary name, args[1] = source, args[2] = destination, rest = flags.
    if args.len() < 3 {
        return Err(
            "legacy mode requires at least two positional arguments: <SOURCE> <DESTINATION>"
                .to_owned(),
        );
    }

    let binary  = args[0].clone();
    let source  = args[1].clone();
    let dest    = args[2].clone();

    let mut out: Vec<OsString> = vec![
        binary,
        OsString::from("copy"),
        source,
        OsString::from("--destination"),
        dest,
    ];
    let mut typed = Vec::new();
    let command = Cli::command();
    let is_value = |next: &&OsString| !is_flag(&command, next);

    let mut rest = args[3..].iter().peekable();
    while let Some(arg) = rest.next() {
        let token = arg.to_string_lossy().into_owned();
        // Everything after `--` is a source to clap, so no flag is applied.
        if token == "--" {
            out.push(arg.clone());
            out.extend(rest.cloned());
            break;
        }
        let mut long = None;
        let mut problem = None;

        if let Some(modern) = lookup(VALUE_FLAGS, &token) {
            long = Some(modern);
            match rest.next_if(is_value) {
                Some(value) => out.extend([OsString::from(modern), value.clone()]),
                None => problem = Some(Status::Error("needs a value")),
            }
        } else if let Some(modern) = lookup(BOOL_FLAGS, &token) {
            long = Some(modern);
            out.push(OsString::from(modern));
        } else if let Some(&(_, takes_value, why)) = REFUSED
            .iter()
            .find(|(legacy, _, _)| token.eq_ignore_ascii_case(legacy))
        {
            if takes_value {
                rest.next_if(is_value);
            }
            problem = Some(Status::Error(why));
        } else if token.eq_ignore_ascii_case("/CNF") {
            problem = Some(Status::Warning("no longer supported, ignored"));
        } else if token.eq_ignore_ascii_case("/QA") || token.eq_ignore_ascii_case("/L") {
            // Nothing to add.
        } else if token.starts_with('/') {
            // Passed through, clap would take it for another source path.
            problem = Some(Status::Error("unknown option"));
        } else {
            // A modern flag, a value or a source: clap's business.
            out.push(arg.clone());
            if !token.starts_with('-') {
                continue;
            }
            // Its value goes with it, even one that starts with `/`.
            if report::takes_next_value(&command, &token) {
                out.extend(rest.next_if(is_value).cloned());
            }
        }

        typed.push(Typed { token, long, problem });
    }

    Ok(Translated { args: out, typed })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(s: &str) -> OsString {
        OsString::from(s)
    }

    fn args(v: &[&str]) -> Vec<OsString> {
        v.iter().map(|s| os(s)).collect()
    }

    fn typed(token: &str, long: Option<&'static str>, problem: Option<Status>) -> Typed {
        Typed { token: token.to_owned(), long, problem }
    }

    #[test]
    fn is_legacy_detects_no_subcommand() {
        assert!(is_legacy(&args(&["richcopy", r"C:\src", r"D:\dst", "/P"])));
    }

    #[test]
    fn is_legacy_false_for_copy_subcommand() {
        assert!(!is_legacy(&args(&["richcopy", "copy", r"C:\src",
                                   "--destination", r"D:\dst"])));
    }

    #[test]
    fn is_legacy_false_for_profile_subcommand() {
        assert!(!is_legacy(&args(&["richcopy", "profile", "list"])));
    }

    #[test]
    fn translate_basic_purge() {
        let translated = translate(&args(&["richcopy", r"C:\src", r"D:\dst", "/P"])).unwrap();
        let s: Vec<String> = translated.args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(s, vec!["richcopy", "copy", r"C:\src",
                           "--destination", r"D:\dst", "--purge"]);
    }

    #[test]
    fn translate_value_flag_threads() {
        let translated = translate(&args(&["richcopy", r"C:\src", r"D:\dst", "/TD", "8"])).unwrap();
        let s: Vec<String> = translated.args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(s, vec!["richcopy", "copy", r"C:\src",
                           "--destination", r"D:\dst", "--threads", "8"]);
    }

    #[test]
    fn translate_multiple_flags() {
        let translated = translate(&args(&[
            "richcopy", r"C:\src", r"D:\dst",
            "/P", "/CT", "/TD", "4", "/NC",
        ])).unwrap();
        let s: Vec<String> = translated.args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(s, vec![
            "richcopy", "copy", r"C:\src", "--destination", r"D:\dst",
            "--purge", "--copy-timestamps", "--threads", "4", "--no-cache",
        ]);
    }

    #[test]
    fn translate_case_insensitive() {
        // Legacy flags may appear in any case in scripts.
        let translated = translate(&args(&["richcopy", r"C:\src", r"D:\dst", "/p", "/ct"])).unwrap();
        let s: Vec<String> = translated.args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(s, vec!["richcopy", "copy", r"C:\src",
                           "--destination", r"D:\dst", "--purge", "--copy-timestamps"]);
    }

    #[test]
    fn translate_qa_appends_to_log() {
        // Append is the default, so /QA adds no option.
        let translated = translate(&args(&["richcopy", r"C:\src", r"D:\dst", "/qa"])).unwrap();
        assert_eq!(translated.args, args(&["richcopy", "copy", r"C:\src", "--destination", r"D:\dst"]));
    }

    fn legacy(rest: &[&str]) -> Translated {
        let mut all = args(&["richcopy", r"C:\src", r"D:\dst"]);
        all.extend(args(rest));
        translate(&all).unwrap()
    }

    /// The translated arguments after `copy <source> --destination <dest>`.
    fn options(translated: &Translated) -> Vec<OsString> {
        translated.args[5..].to_vec()
    }

    #[test]
    fn unknown_flag_is_an_error() {
        let t = legacy(&["/ZZ"]);
        assert_eq!(t.typed, [typed("/ZZ", None, Some(Status::Error("unknown option")))]);
        assert!(options(&t).is_empty());
    }

    #[test]
    fn value_flag_without_a_value_is_an_error() {
        let missing = Some(Status::Error("needs a value"));

        let t = legacy(&["/td"]);
        assert_eq!(t.typed, [typed("/td", Some("--threads"), missing.clone())]);
        assert!(options(&t).is_empty());

        for next in ["/P", "/qa", "/EA", "--verify"] {
            let t = legacy(&["/TD", next]);
            assert_eq!(t.typed[0], typed("/TD", Some("--threads"), missing.clone()), "{next}");
            assert_eq!(t.typed.len(), 2, "{next}");
        }
        assert_eq!(options(&legacy(&["/TD", "/P"])), args(&["--purge"]));
    }

    #[test]
    fn ftp_is_an_error_and_takes_its_value() {
        let t = legacy(&["/EA", "x", "/P"]);
        assert_eq!(
            t.typed[0],
            typed("/EA", None, Some(Status::Error("FTP is not supported")))
        );
        assert_eq!(options(&t), args(&["--purge"]));
        assert_eq!(options(&legacy(&["/EA", "/P"])), args(&["--purge"]));
    }

    #[test]
    fn cnf_warns_and_leaves_the_log_on() {
        let t = legacy(&["/CNF"]);
        assert_eq!(
            t.typed,
            [typed("/CNF", None, Some(Status::Warning("no longer supported, ignored")))]
        );
        assert!(options(&t).is_empty());
    }

    #[test]
    fn qa_is_recorded_and_adds_nothing() {
        let t = legacy(&["/QA"]);
        assert_eq!(t.typed, [typed("/QA", None, None)]);
        assert!(options(&t).is_empty());
    }

    #[test]
    fn unix_path_value_is_kept() {
        let t = legacy(&["/QP", "/var/log/x.log"]);
        assert_eq!(t.typed, [typed("/QP", Some("--log-file"), None)]);
        assert_eq!(options(&t), args(&["--log-file", "/var/log/x.log"]));
    }

    #[test]
    fn modern_flags_are_recorded_and_their_values_are_not() {
        let t = legacy(&["--threads", "2", "--verify"]);
        assert_eq!(
            t.typed,
            [typed("--threads", None, None), typed("--verify", None, None)]
        );
        assert_eq!(options(&t), args(&["--threads", "2", "--verify"]));
    }

    #[test]
    fn a_short_flag_is_not_a_value() {
        for short in ["-n", "-nP", "-h", "-V"] {
            let t = legacy(&["/TD", short]);
            assert_eq!(
                t.typed[0],
                typed("/TD", Some("--threads"), Some(Status::Error("needs a value"))),
                "{short}"
            );
            assert_eq!(t.typed[1], typed(short, None, None), "{short}");
            assert_eq!(options(&t), args(&[short]), "{short}");

            let t = legacy(&["/EA", short]);
            assert_eq!(t.typed[1], typed(short, None, None), "{short}");
            assert_eq!(options(&t), args(&[short]), "{short}");
        }
    }

    #[test]
    fn nothing_after_the_terminator_is_translated_or_recorded() {
        let t = legacy(&["/CT", "--", "/P", "--verify", "/ZZ"]);
        assert_eq!(t.typed, [typed("/CT", Some("--copy-timestamps"), None)]);
        assert_eq!(
            options(&t),
            args(&["--copy-timestamps", "--", "/P", "--verify", "/ZZ"])
        );
    }

    #[test]
    fn a_modern_option_keeps_its_path_value() {
        for flag in ["--log-file", "-nd"] {
            let t = legacy(&[flag, "/tmp/x.log"]);
            assert!(t.typed.iter().all(|f| f.problem.is_none()), "{flag}: {:?}", t.typed);
            assert_eq!(t.typed.len(), 1, "{flag}");
            assert_eq!(options(&t), args(&[flag, "/tmp/x.log"]), "{flag}");
        }

        // A value already attached leaves the next token alone.
        for flag in ["--log-file=a", "-da", "--verify", "-n"] {
            let t = legacy(&[flag, "/ZZ"]);
            assert_eq!(
                t.typed[1],
                typed("/ZZ", None, Some(Status::Error("unknown option"))),
                "{flag}"
            );
        }
    }

    #[test]
    fn l_is_accepted_and_adds_nothing() {
        let t = legacy(&["/l", "/SD", "5"]);
        assert_eq!(
            t.typed,
            [typed("/l", None, None), typed("/SD", Some("--set-date"), None)]
        );
        assert_eq!(options(&t), args(&["--set-date", "5"]));
        assert_eq!(
            legacy(&["/TD", "/L"]).typed[0].problem,
            Some(Status::Error("needs a value"))
        );
    }

    #[test]
    fn translate_requires_source_and_dest() {
        assert!(translate(&args(&["richcopy"])).is_err());
        assert!(translate(&args(&["richcopy", r"C:\src"])).is_err());
    }
}
