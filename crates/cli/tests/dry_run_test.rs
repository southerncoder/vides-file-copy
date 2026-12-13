use std::fs;

#[test]
fn dry_run_lists_what_purge_would_delete() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&dst).unwrap();
    fs::write(dst.join("orphan.txt"), "x").unwrap();

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_videscopy"))
        .arg("copy")
        .arg(&src)
        .arg("--destination")
        .arg(&dst)
        .args(["--purge", "--dry-run"])
        .env_remove("RUST_LOG")
        .output()
        .unwrap();

    let log = String::from_utf8_lossy(&output.stdout) + String::from_utf8_lossy(&output.stderr);
    assert!(log.contains("would purge"), "{log}");
    assert!(dst.join("orphan.txt").exists());
}

#[test]
fn profile_with_hooks_needs_allow_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("a.txt"), "a").unwrap();
    let videscopy = || {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_videscopy"));
        command.env("VIDESCOPY_PROFILE_DIR", tmp.path().join("profiles"));
        command
    };
    let saved = videscopy()
        .args(["profile", "save", "p"])
        .arg(&src)
        .arg("--destination")
        .arg(&dst)
        .args(["--post-command", "some-hook-program"])
        .output()
        .unwrap();
    assert!(saved.status.success(), "{}", String::from_utf8_lossy(&saved.stderr));

    let refused = videscopy().args(["profile", "run", "p"]).output().unwrap();
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("some-hook-program"));
    assert!(!dst.exists());

    let allowed = videscopy().args(["profile", "run", "p", "--allow-hooks"]).output().unwrap();
    assert!(allowed.status.success(), "{}", String::from_utf8_lossy(&allowed.stderr));
}

#[test]
fn profile_run_prints_ignored_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("a.txt"), "a").unwrap();
    let videscopy = || {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_videscopy"));
        command.env("VIDESCOPY_PROFILE_DIR", tmp.path().join("profiles"));
        command
    };
    let saved = videscopy()
        .args(["profile", "save", "p"])
        .arg(&src)
        .arg("--destination")
        .arg(&dst)
        .args(["--search-threads", "8"])
        .output()
        .unwrap();
    assert!(saved.status.success(), "{}", String::from_utf8_lossy(&saved.stderr));

    let run = videscopy().args(["profile", "run", "p"]).output().unwrap();

    let text = [run.stdout, run.stderr].concat();
    let text = String::from_utf8_lossy(&text);
    assert!(text.contains("search threads"), "{text}");
}
