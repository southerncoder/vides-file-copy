use std::fs;

#[test]
fn dry_run_lists_what_purge_would_delete() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&dst).unwrap();
    fs::write(dst.join("orphan.txt"), "x").unwrap();

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_videcopy"))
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
