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
    let output = job.legacy(&["/P", "/SC", "9"]);
    assert!(output.status.success());
    assert_eq!(
        option_lines(&output),
        [
            "ok      /P (--purge)",
            "warning /SC (--queue-depth): no longer supported, ignored",
        ]
    );
    assert!(job.copied());
}

#[test]
fn quiet_hides_ok_only() {
    let job = Job::new();
    let output = job.modern(&["-q", "--verify", "--queue-depth", "9"]);
    assert!(output.status.success());
    assert_eq!(
        option_lines(&output),
        ["warning --queue-depth: no longer supported, ignored"]
    );
}

#[test]
fn unknown_flag_stops_the_job() {
    let job = Job::new();
    let output = job.legacy(&["/ZZ", "/SC", "9"]);
    assert!(!output.status.success());
    assert_eq!(
        option_lines(&output),
        [
            "error   /ZZ: unknown option",
            "warning /SC (--queue-depth): no longer supported, ignored",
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
