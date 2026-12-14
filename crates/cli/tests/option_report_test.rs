//! Every typed option is reported as `ok`, `warning` or `error` on stderr.

use assert_cmd::prelude::*;
use std::fs;
use std::process::{Command, Output};
use tempfile::TempDir;

struct Job {
    src: TempDir,
    dst: TempDir,
}

impl Job {
    /// A source directory holding one file, and an empty destination.
    fn new() -> Self {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        fs::write(src.path().join("a.txt"), b"a").unwrap();
        Self { src, dst }
    }

    fn legacy(&self, options: &[&str]) -> Output {
        Command::cargo_bin("videscopy")
            .unwrap()
            .arg(self.src.path())
            .arg(self.dst.path())
            .args(options)
            .output()
            .unwrap()
    }

    fn modern(&self, options: &[&str]) -> Output {
        Command::cargo_bin("videscopy")
            .unwrap()
            .arg("copy")
            .arg(self.src.path())
            .arg("--destination")
            .arg(self.dst.path())
            .args(options)
            .output()
            .unwrap()
    }

    fn copied(&self) -> bool {
        self.dst.path().join("a.txt").exists()
    }
}

fn option_lines(output: &Output) -> Vec<String> {
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .filter(|line| {
            ["ok ", "warning ", "error "]
                .iter()
                .any(|status| line.starts_with(status))
        })
        .map(str::to_owned)
        .collect()
}

#[test]
fn no_options_prints_no_option_lines() {
    let job = Job::new();
    let output = job.modern(&[]);
    assert!(output.status.success());
    assert_eq!(option_lines(&output), Vec::<String>::new());
}

#[test]
fn good_and_warned_options_are_listed() {
    let job = Job::new();
    let output = job.legacy(&["/P", "/TS", "9"]);
    assert!(output.status.success());
    assert_eq!(
        option_lines(&output),
        [
            "ok      /P (--purge)",
            "warning /TS (--search-threads): no longer supported, ignored",
        ]
    );
    assert!(job.copied());
}

#[test]
fn quiet_hides_ok_only() {
    let job = Job::new();
    let output = job.modern(&["-q", "--verify", "--search-threads", "9"]);
    assert!(output.status.success());
    assert_eq!(
        option_lines(&output),
        ["warning --search-threads: no longer supported, ignored"]
    );
}

#[test]
fn unknown_flag_stops_the_job() {
    let job = Job::new();
    let output = job.legacy(&["/ZZ", "/TS", "9"]);
    assert!(!output.status.success());
    assert_eq!(
        option_lines(&output),
        [
            "error   /ZZ: unknown option",
            "warning /TS (--search-threads): no longer supported, ignored",
        ]
    );
    assert!(!job.copied());
}

#[test]
fn modern_order_and_spelling() {
    let job = Job::new();
    let output = job.modern(&["-P", "--verify"]);
    assert!(output.status.success());
    assert_eq!(option_lines(&output), ["ok      -P", "ok      --verify"]);
}

#[test]
fn every_occurrence_and_short_cluster_is_listed() {
    let job = Job::new();
    let output = job.modern(&["-nP", "--exclude-files=x", "--exclude-files", "y"]);
    assert!(output.status.success());
    assert_eq!(
        option_lines(&output),
        [
            "ok      -n",
            "ok      -P",
            "ok      --exclude-files",
            "ok      --exclude-files",
        ]
    );
}

#[test]
fn modern_option_in_a_legacy_command_is_listed() {
    let job = Job::new();
    let output = job.legacy(&["/P", "--verify"]);
    assert!(output.status.success());
    assert_eq!(
        option_lines(&output),
        ["ok      /P (--purge)", "ok      --verify"]
    );
}

/// When clap rejects the arguments, the legacy errors are still shown.
#[test]
fn legacy_errors_are_shown_with_the_parser_message() {
    let job = Job::new();
    let output = job.legacy(&["/ZZ", "/TD", "many"]);
    assert!(!output.status.success());
    assert_eq!(option_lines(&output), ["error   /ZZ: unknown option"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("invalid value 'many'"), "{stderr}");
    assert!(!job.copied());
}

#[test]
fn profile_save_reports_and_refuses_on_error() {
    let job = Job::new();
    let profiles = tempfile::tempdir().unwrap();
    let videscopy = |args: &[&str]| {
        Command::cargo_bin("videscopy")
            .unwrap()
            .env("VIDESCOPY_PROFILE_DIR", profiles.path())
            .args(args)
            .output()
            .unwrap()
    };
    let src = job.src.path().to_str().unwrap();
    let dst = job.dst.path().to_str().unwrap();

    let saved = videscopy(&["profile", "save", "one", src, "-d", dst, "--purge"]);
    assert!(saved.status.success());
    assert_eq!(option_lines(&saved), ["ok      --purge"]);

    let ran = videscopy(&["profile", "run", "one", "--allow-hooks"]);
    assert!(ran.status.success());
    assert_eq!(option_lines(&ran), ["ok      --allow-hooks"]);

    let refused = videscopy(&["profile", "save", "two", src, "-d", dst, "--security-same-skip"]);
    assert!(!refused.status.success());
    assert_eq!(
        option_lines(&refused),
        ["error   --security-same-skip: not supported"]
    );
    assert!(!profiles.path().join("two.json").exists());
}

#[test]
fn a_short_flag_after_a_value_flag_is_reported() {
    let job = Job::new();
    let output = job.legacy(&["/TD", "-n"]);
    assert!(!output.status.success());
    assert_eq!(
        option_lines(&output),
        ["error   /TD (--threads): needs a value", "ok      -n"]
    );
}

#[test]
fn nothing_after_the_terminator_is_reported_as_applied() {
    let job = Job::new();
    let output = job.legacy(&["-n", "--", "/P"]);
    assert_eq!(option_lines(&output), ["ok      -n"]);
}

#[cfg(unix)]
#[test]
fn a_modern_path_value_in_a_legacy_command_is_not_an_option() {
    let job = Job::new();
    let log = job.src.path().with_extension("log");
    let output = job.legacy(&["-n", "--log-file", log.to_str().unwrap()]);
    let _ = fs::remove_file(&log);
    assert!(output.status.success());
    assert_eq!(option_lines(&output), ["ok      -n", "ok      --log-file"]);
}

#[test]
fn an_error_line_fails_even_with_help() {
    let job = Job::new();
    for flag in ["--help", "--version"] {
        let output = job.legacy(&["/ZZ", flag]);
        assert!(!output.status.success(), "{flag}");
        assert_eq!(option_lines(&output), ["error   /ZZ: unknown option"], "{flag}");
    }
    assert!(job.legacy(&["--help"]).status.success());
}

#[test]
fn legacy_l_with_a_date_is_accepted() {
    let job = Job::new();
    let output = job.legacy(&["/L", "/SD", "1000000000"]);
    assert!(output.status.success());
    assert_eq!(
        option_lines(&output),
        ["ok      /L", "ok      /SD (--set-date)"]
    );
    assert!(job.copied());
}

/// Runs `videscopy` with profiles kept in `profiles`.
fn with_profiles(profiles: &TempDir, args: &[&str]) -> Output {
    Command::cargo_bin("videscopy")
        .unwrap()
        .env("VIDESCOPY_PROFILE_DIR", profiles.path())
        .args(args)
        .output()
        .unwrap()
}

fn mentions_ignored_setting(output: &Output) -> bool {
    [&output.stdout, &output.stderr]
        .iter()
        .any(|stream| String::from_utf8_lossy(stream).contains("ignored setting"))
}

/// A typed option already has its line; only a profile run needs the engine's.
#[test]
fn an_ignored_setting_is_reported_once() {
    let job = Job::new();
    for options in [&["--search-threads", "9"][..], &["--search-threads", "9", "--progress"]] {
        let output = job.modern(options);
        assert!(output.status.success());
        assert!(!mentions_ignored_setting(&output), "{options:?}");
    }

    let profiles = tempfile::tempdir().unwrap();
    let src = job.src.path().to_str().unwrap();
    let dst = job.dst.path().to_str().unwrap();
    let saved = with_profiles(
        &profiles,
        &["profile", "save", "one", src, "-d", dst, "--search-threads", "9"],
    );
    assert!(saved.status.success());
    let ran = with_profiles(&profiles, &["profile", "run", "one"]);
    assert!(ran.status.success());
    assert!(mentions_ignored_setting(&ran));
}

#[cfg(not(windows))]
#[test]
fn a_refused_exclusion_copies_and_purges_nothing() {
    let job = Job::new();
    let orphan = job.dst.path().join("orphan.txt");
    fs::write(&orphan, b"o").unwrap();

    let output = job.legacy(&["/EFS", "/P"]);

    assert!(!output.status.success());
    assert!(!job.copied());
    assert!(orphan.exists());
}

/// A profile can be written on Windows, or by hand, and run elsewhere.
#[cfg(not(windows))]
#[test]
fn a_profile_with_an_attribute_filter_is_refused() {
    let job = Job::new();
    let orphan = job.dst.path().join("orphan.txt");
    fs::write(&orphan, b"o").unwrap();
    let profiles = tempfile::tempdir().unwrap();
    let src = job.src.path().to_str().unwrap();
    let dst = job.dst.path().to_str().unwrap();
    let saved = with_profiles(&profiles, &["profile", "save", "one", src, "-d", dst, "--purge"]);
    assert!(saved.status.success());
    let path = profiles.path().join("one.json");
    let mut profile: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    profile["filter"]["exclude_file_attrs"]["system"] = true.into();
    fs::write(&path, profile.to_string()).unwrap();

    let ran = with_profiles(&profiles, &["profile", "run", "one"]);

    assert!(!ran.status.success());
    let stderr = String::from_utf8_lossy(&ran.stderr);
    assert!(stderr.contains("attribute"), "{stderr}");
    assert!(!job.copied());
    assert!(orphan.exists());
}

#[test]
fn a_priority_that_can_be_set_is_ok() {
    let job = Job::new();
    let output = job.legacy(&["/PP", "below-normal"]);
    assert!(output.status.success());
    assert_eq!(option_lines(&output), ["ok      /PP (--priority)"]);
}

/// Unprivileged Unix refuses to raise priority; root is not refused.
#[cfg(unix)]
#[test]
fn a_refused_priority_is_a_warning_and_the_job_succeeds() {
    use std::os::unix::fs::MetadataExt;
    if fs::metadata("/proc/self").is_ok_and(|m| m.uid() == 0) {
        return;
    }
    const WHY: &str = "not permitted; priority not changed";
    let engine_repeats = |output: &Output| {
        [&output.stdout, &output.stderr]
            .iter()
            .any(|stream| String::from_utf8_lossy(stream).contains("Operation not permitted")
                || String::from_utf8_lossy(stream).contains("Permission denied"))
    };

    let job = Job::new();
    let output = job.legacy(&["/PP", "high"]);
    assert!(output.status.success());
    assert!(job.copied());
    assert_eq!(
        option_lines(&output),
        [format!("warning /PP (--priority): {WHY}")]
    );
    assert!(!engine_repeats(&output), "reported twice");

    let job = Job::new();
    let output = job.modern(&["--quiet", "--dry-run", "--priority=high"]);
    assert!(output.status.success());
    assert_eq!(option_lines(&output), [format!("warning --priority: {WHY}")]);

    // A profile has no option line at run time, so the engine says it.
    let profiles = tempfile::tempdir().unwrap();
    let src = job.src.path().to_str().unwrap();
    let dst = job.dst.path().to_str().unwrap();
    let saved = with_profiles(
        &profiles,
        &["profile", "save", "one", src, "-d", dst, "--priority", "high"],
    );
    assert!(saved.status.success());
    assert_eq!(option_lines(&saved), [format!("warning --priority: {WHY}")]);
    let ran = with_profiles(&profiles, &["profile", "run", "one"]);
    assert!(ran.status.success());
    assert!(job.copied());
    assert!(engine_repeats(&ran));
}

#[test]
fn a_time_field_without_a_time_comparison_warns() {
    const WHY: &str = "has no effect without /TSS, /TSD or /TSU";

    let job = Job::new();
    let output = job.legacy(&["/CCD", "/CLA", "/CLW"]);
    assert!(output.status.success());
    assert_eq!(
        option_lines(&output),
        [
            format!("warning /CCD (--check-created): {WHY}"),
            format!("warning /CLA (--check-last-access): {WHY}"),
            format!("warning /CLW (--check-last-write): {WHY}"),
        ]
    );

    let output = job.modern(&[
        "--check-created",
        "--check-last-access",
        "--check-last-write",
        "--quiet",
    ]);
    assert!(output.status.success());
    assert_eq!(
        option_lines(&output),
        [
            format!("warning --check-created: {WHY}"),
            format!("warning --check-last-access: {WHY}"),
            format!("warning --check-last-write: {WHY}"),
        ]
    );
}

#[test]
fn a_time_field_with_a_time_comparison_is_ok() {
    let job = Job::new();
    for predicate in ["/TSS", "/TSD", "/TSU"] {
        let output = job.legacy(&["/CCD", "/CLA", "/CLW", predicate]);
        assert!(output.status.success(), "{predicate}");
        assert_eq!(
            option_lines(&output)[..3],
            [
                "ok      /CCD (--check-created)",
                "ok      /CLA (--check-last-access)",
                "ok      /CLW (--check-last-write)",
            ],
            "{predicate}"
        );
    }
}

const LOG_FIELDS: [&str; 14] = [
    "/US", "/UD", "/UC", "/UPF", "/UPC", "/UPS", "/UFC", "/UCS", "/USC", "/USS", "/USD", "/UPR",
    "/UET", "/UE",
];

#[test]
fn log_field_options_with_a_log_file_are_ok() {
    let job = Job::new();
    let logs = tempfile::tempdir().unwrap();
    let log = logs.path().join("job.log");
    let mut options = vec!["/QP", log.to_str().unwrap()];
    options.extend(LOG_FIELDS);

    let output = job.legacy(&options);

    assert!(output.status.success());
    let lines = option_lines(&output);
    assert_eq!(lines.len(), LOG_FIELDS.len() + 1);
    assert!(lines.iter().all(|line| line.starts_with("ok ")), "{lines:?}");
}

#[test]
fn log_field_options_without_a_log_file_warn() {
    const WHY: &str = "has no effect without /QP";
    let job = Job::new();

    let output = job.legacy(&LOG_FIELDS);

    assert!(output.status.success());
    assert!(job.copied());
    let lines = option_lines(&output);
    assert_eq!(lines.len(), LOG_FIELDS.len());
    for (line, flag) in lines.iter().zip(LOG_FIELDS) {
        assert!(line.starts_with(&format!("warning {flag} (--")), "{line}");
        assert!(line.ends_with(&format!("): {WHY}")), "{line}");
    }

    let output = job.modern(&["--error-log", "--log-copied", "--no-log"]);
    assert!(output.status.success());
    assert_eq!(
        option_lines(&output),
        [
            format!("warning --error-log: {WHY}"),
            format!("warning --log-copied: {WHY}"),
            "ok      --no-log".to_owned(),
        ]
    );
}

#[test]
fn a_failure_left_out_of_the_log_is_still_reported() {
    let job = Job::new();
    // A folder where the file should go makes the copy fail.
    fs::create_dir(job.dst.path().join("a.txt")).unwrap();
    let logs = tempfile::tempdir().unwrap();
    let log = logs.path().join("job.log");

    let output = job.legacy(&["/QP", log.to_str().unwrap(), "/UC"]);

    assert!(!output.status.success());
    let console = [&output.stdout, &output.stderr].map(|s| String::from_utf8_lossy(s).into_owned());
    assert!(console.join("").contains("copy failed"), "{console:?}");
    assert!(console[1].contains("1 failed"), "{console:?}");
    assert!(!fs::read_to_string(&log).unwrap().contains("\"failed\""));
}

#[test]
fn read_only_and_hidden_options_are_applied() {
    let job = Job::new();
    fs::write(job.src.path().join(".env"), b"e").unwrap();

    let output = job.legacy(&["/EFH", "/EDH", "/FAD", "/-R"]);

    assert!(output.status.success());
    assert_eq!(
        option_lines(&output),
        [
            "ok      /EFH (--exclude-hidden)",
            "ok      /EDH (--exclude-dir-hidden)",
            "ok      /FAD (--copy-if-attrs-diff)",
            "ok      /-R (--clear-readonly)",
        ]
    );
    assert!(job.copied());
    #[cfg(not(windows))]
    assert!(!job.dst.path().join(".env").exists());
}

/// Hiding a file elsewhere would mean renaming it.
#[cfg(not(windows))]
#[test]
fn setting_hidden_stays_an_error() {
    let job = Job::new();
    let output = job.legacy(&["/+H"]);
    assert!(!output.status.success());
    assert_eq!(
        option_lines(&output),
        ["error   /+H (--set-hidden): not supported on this system; \
          hiding a file would rename it"]
    );
    assert!(!job.copied());
}

#[test]
fn comparisons_that_ne_skips_warn() {
    const WHY: &str = "has no effect with /NE";

    let job = Job::new();
    let output = job.legacy(&["/NE", "/TSD", "/CCD", "/FSD", "/FAD"]);
    assert!(output.status.success());
    let lines = option_lines(&output);
    assert_eq!(lines[0], "ok      /NE (--not-exists)");
    assert_eq!(
        lines[1..],
        [
            format!("warning /TSD (--copy-if-ts-diff): {WHY}"),
            format!("warning /CCD (--check-created): {WHY}"),
            format!("warning /FSD (--copy-if-size-diff): {WHY}"),
            format!("warning /FAD (--copy-if-attrs-diff): {WHY}"),
        ]
    );
}

#[test]
fn a_repeated_switch_runs_and_each_gets_a_line() {
    let job = Job::new();
    let output = job.legacy(&["/V", "/V", "/T", "/W"]);
    assert!(output.status.success());
    assert!(job.copied());
    assert_eq!(
        option_lines(&output),
        [
            "ok      /V (--verify)",
            "ok      /V (--verify)",
            "ok      /T (--wait-for-source)",
            "ok      /W (--wait-for-source)",
        ]
    );
}

#[cfg(windows)]
#[test]
fn security_copy_with_nothing_selected_is_an_error_line() {
    let job = Job::new();
    let output = job.legacy(&["/CSA"]);
    assert!(!output.status.success());
    assert!(!job.copied());
    assert_eq!(
        option_lines(&output),
        ["error   /CSA (--copy-security): needs /CSD, /CSG, /CSO or /CSS"]
    );
}

#[test]
fn original_flags_that_were_never_built_say_why() {
    let job = Job::new();
    let output = job.legacy(&[
        "/+C", "/+I", "/+O", "/-C", "/-I", "/-O", "/IDC", "/IDI", "/IDE", "/IDT", "/IDO", "/EDC",
        "/EDI", "/EDE", "/EDT", "/EDO",
    ]);
    assert!(!output.status.success());
    assert!(!job.copied());

    let mut expected = Vec::new();
    for flag in ["/+C", "/+I", "/+O", "/-C", "/-I", "/-O"] {
        expected.push(format!(
            "error   {flag}: setting or clearing this attribute is not supported"
        ));
    }
    for flag in ["/IDC", "/IDI", "/IDE", "/IDT", "/IDO", "/EDC", "/EDI", "/EDE", "/EDT", "/EDO"] {
        expected.push(format!(
            "error   {flag}: filtering folders by this attribute is not supported; \
             the wrong folders would be copied"
        ));
    }
    assert_eq!(option_lines(&output), expected);
}

#[test]
fn a_refused_flag_takes_its_value_without_printing_it() {
    let job = Job::new();
    let output = job.legacy(&["/PF", "old.rcx", "/ep", "hunter2"]);
    assert!(!output.status.success());
    assert!(!job.copied());
    assert_eq!(
        option_lines(&output),
        [
            "error   /PF: profile files are no longer supported; use `profile run <name>`",
            "error   /ep: FTP is not supported",
        ]
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("hunter2") && !stderr.contains("old.rcx"), "{stderr}");
}
