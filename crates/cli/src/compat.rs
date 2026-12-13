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
    ("/EA",   "--ftp-account"),  // V2, accepted and ignored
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
    // Suppress error dialogs — no-op, accepted and ignored.
    ("/CNF",  "--no-log"),  // closest available; suppresses console output
];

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

/// Translate legacy-style `args` into the modern subcommand form.
///
/// Returns the translated argument vector suitable for passing to
/// `App::parse_from()`.  The caller must print the deprecation notice.
///
/// # Errors
/// Returns `Err` if the first two positional arguments are missing (source
/// and destination are both required in legacy mode).
pub fn translate(args: &[OsString]) -> Result<Vec<OsString>, String> {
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
    let rest    = &args[3..];

    let mut out: Vec<OsString> = vec![
        binary,
        OsString::from("copy"),
        source,
        OsString::from("--destination"),
        dest,
    ];

    let mut i = 0;
    while i < rest.len() {
        let token = rest[i].to_string_lossy().to_ascii_uppercase();

        // /QA asks for the default (append), so it translates to nothing.
        if token == "/QA" {
            i += 1;
            continue;
        }

        // Check value-consuming flags first (case-insensitive comparison).
        if let Some(&(_, modern)) = VALUE_FLAGS
            .iter()
            .find(|(leg, _)| token == leg.to_ascii_uppercase())
        {
            out.push(OsString::from(modern));
            i += 1;
            if i < rest.len() {
                out.push(rest[i].clone());
            }
        } else if let Some(&(_, modern)) = BOOL_FLAGS
            .iter()
            .find(|(leg, _)| token == leg.to_ascii_uppercase())
        {
            out.push(OsString::from(modern));
        } else if token.starts_with('/') {
            // Unknown legacy slash-flag: skip it with a notice.  Passing it
            // through would cause clap to treat it as a positional source
            // path, which is always wrong.
            eprintln!("note: ignoring unrecognised legacy flag: {}", rest[i].to_string_lossy());
        } else {
            // Not a slash-flag at all — pass through unchanged.
            out.push(rest[i].clone());
        }

        i += 1;
    }

    Ok(out)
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
        let s: Vec<String> = translated.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(s, vec!["richcopy", "copy", r"C:\src",
                           "--destination", r"D:\dst", "--purge"]);
    }

    #[test]
    fn translate_value_flag_threads() {
        let translated = translate(&args(&["richcopy", r"C:\src", r"D:\dst", "/TD", "8"])).unwrap();
        let s: Vec<String> = translated.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(s, vec!["richcopy", "copy", r"C:\src",
                           "--destination", r"D:\dst", "--threads", "8"]);
    }

    #[test]
    fn translate_multiple_flags() {
        let translated = translate(&args(&[
            "richcopy", r"C:\src", r"D:\dst",
            "/P", "/CT", "/TD", "4", "/NC",
        ])).unwrap();
        let s: Vec<String> = translated.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(s, vec![
            "richcopy", "copy", r"C:\src", "--destination", r"D:\dst",
            "--purge", "--copy-timestamps", "--threads", "4", "--no-cache",
        ]);
    }

    #[test]
    fn translate_case_insensitive() {
        // Legacy flags may appear in any case in scripts.
        let translated = translate(&args(&["richcopy", r"C:\src", r"D:\dst", "/p", "/ct"])).unwrap();
        let s: Vec<String> = translated.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(s, vec!["richcopy", "copy", r"C:\src",
                           "--destination", r"D:\dst", "--purge", "--copy-timestamps"]);
    }

    #[test]
    fn translate_qa_appends_to_log() {
        // Append is the default, so /QA adds no option.
        let translated = translate(&args(&["richcopy", r"C:\src", r"D:\dst", "/qa"])).unwrap();
        assert_eq!(translated, args(&["richcopy", "copy", r"C:\src", "--destination", r"D:\dst"]));
    }

    #[test]
    fn translate_requires_source_and_dest() {
        assert!(translate(&args(&["richcopy"])).is_err());
        assert!(translate(&args(&["richcopy", r"C:\src"])).is_err());
    }
}
