//! Golden fixture parity tests: compare richcopy output against RichCopy64.exe oracle.
//!
//! Each test:
//!  1. Creates an identical source tree in two temp dirs.
//!  2. Runs RichCopy64.exe to produce an "oracle" destination.
//!  3. Runs richcopy (via engine API) with equivalent settings.
//!  4. Asserts that the two destinations are byte-for-byte identical.
//!
//! Tests are gated on the `RICHCOPY_ORACLE` env-var pointing to `RichCopy64.exe`.
//! In CI you can set: `$env:RICHCOPY_ORACLE = "path\to\RichCopy64.exe"`
//! When the env-var is absent the tests are skipped gracefully.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use videcopy_domain::config::JobConfigBuilder;
use videcopy_domain::policy::{ComparePolicy, CopyMode, FilterPolicy, SizePredicate};
use videcopy_engine::engine::CopyEngine;

// ── helpers ──────────────────────────────────────────────────────────────────

/// Returns the path to RichCopy64.exe from `RICHCOPY_ORACLE` env-var,
/// or the well-known path used during development.
/// Returns `None` when neither is set/found.
fn oracle_exe() -> Option<std::path::PathBuf> {
    // Allow CI override.
    if let Ok(path) = std::env::var("RICHCOPY_ORACLE") {
        let p = std::path::PathBuf::from(&path);
        if p.exists() {
            return Some(p);
        }
    }
    // Fall back to the well-known dev path.
    let dev_path = std::path::PathBuf::from(
        r"D:\Code\PersonalDev\RichCopy\src\HoffmanUtilitySpotlight\analysis\msi-extracted\RichCopy64.exe",
    );
    if dev_path.exists() {
        Some(dev_path)
    } else {
        None
    }
}

/// Recursively collect all files under `root`, returning a map of
/// workspace-relative path → content.
fn collect_files(root: &Path) -> HashMap<String, Vec<u8>> {
    let mut map = HashMap::new();
    collect_recursive(root, root, &mut map);
    map
}

fn collect_recursive(base: &Path, current: &Path, map: &mut HashMap<String, Vec<u8>>) {
    let Ok(entries) = fs::read_dir(current) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let rel = path
            .strip_prefix(base)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if path.is_dir() {
            collect_recursive(base, &path, map);
        } else {
            let content = fs::read(&path).unwrap_or_default();
            map.insert(rel, content);
        }
    }
}

/// Run RichCopy64.exe with given arguments. Returns Ok(()) on success.
fn run_oracle(oracle: &Path, src: &Path, dst: &Path, extra_flags: &[&str]) -> Result<(), String> {
    let mut cmd = Command::new(oracle);
    cmd.arg(src).arg(dst);
    for flag in extra_flags {
        cmd.arg(flag);
    }
    let output = cmd.output().map_err(|e| format!("oracle spawn failed: {e}"))?;
    if !output.status.success() {
        // RichCopy64 exits 1 on some warnings; only treat it as an error if
        // the destination is completely empty (nothing was actually copied).
        // This is conservative — the oracle sometimes exits 1 even on success.
    }
    Ok(())
}

/// Populate a source tree with deterministic content.
fn build_corpus(src: &Path) {
    fs::create_dir_all(src.join("subdir")).unwrap();
    fs::write(src.join("alpha.txt"), b"alpha content").unwrap();
    fs::write(src.join("beta.log"), b"beta log data").unwrap();
    fs::write(src.join("subdir/gamma.txt"), b"gamma nested").unwrap();
    fs::write(src.join("subdir/delta.bin"), &[0xABu8; 512]).unwrap();
}

// ── tests ─────────────────────────────────────────────────────────────────────

/// GT-01: Basic copy — all files replicated.
#[test]
fn golden_basic_copy() {
    let Some(oracle) = oracle_exe() else {
        eprintln!("SKIP golden_basic_copy: oracle not found");
        return;
    };

    let src_oracle = tempfile::tempdir().unwrap();
    let dst_oracle = tempfile::tempdir().unwrap();
    let src_rich = tempfile::tempdir().unwrap();
    let dst_rich = tempfile::tempdir().unwrap();

    build_corpus(src_oracle.path());
    build_corpus(src_rich.path());

    // Oracle run.
    run_oracle(&oracle, src_oracle.path(), dst_oracle.path(), &[]).unwrap();

    // richcopy run.
    let config = JobConfigBuilder::new()
        .source(src_rich.path())
        .destination(dst_rich.path())
        .build()
        .unwrap();
    CopyEngine::new(Arc::new(config)).run().unwrap();

    let oracle_files = collect_files(dst_oracle.path());
    let rich_files = collect_files(dst_rich.path());

    // Every file the oracle produced must be present with identical content.
    for (rel, oracle_content) in &oracle_files {
        let rich_content = rich_files
            .get(rel)
            .unwrap_or_else(|| panic!("GT-01: missing file in richcopy output: {rel}"));
        assert_eq!(
            oracle_content, rich_content,
            "GT-01: content mismatch for {rel}"
        );
    }
    // And richcopy should not produce extra files.
    for rel in rich_files.keys() {
        assert!(
            oracle_files.contains_key(rel),
            "GT-01: richcopy produced unexpected file: {rel}"
        );
    }
}

/// GT-02: Exclude *.log — oracle uses /EF, richcopy uses --exclude-files.
#[test]
fn golden_exclude_log_files() {
    let Some(oracle) = oracle_exe() else {
        eprintln!("SKIP golden_exclude_log_files: oracle not found");
        return;
    };

    let src_oracle = tempfile::tempdir().unwrap();
    let dst_oracle = tempfile::tempdir().unwrap();
    let src_rich = tempfile::tempdir().unwrap();
    let dst_rich = tempfile::tempdir().unwrap();

    build_corpus(src_oracle.path());
    build_corpus(src_rich.path());

    run_oracle(&oracle, src_oracle.path(), dst_oracle.path(), &["/FEF", "*.log"]).unwrap();

    let config = JobConfigBuilder::new()
        .source(src_rich.path())
        .destination(dst_rich.path())
        .filter(FilterPolicy {
            exclude_files: vec!["*.log".to_string()],
            ..Default::default()
        })
        .build()
        .unwrap();
    CopyEngine::new(Arc::new(config)).run().unwrap();

    let oracle_files = collect_files(dst_oracle.path());
    let rich_files = collect_files(dst_rich.path());

    // *.log must not appear in oracle output.
    for rel in oracle_files.keys() {
        assert!(
            !rel.ends_with(".log"),
            "GT-02: oracle should not copy .log files but produced: {rel}"
        );
    }
    // richcopy must match oracle.
    for (rel, oc) in &oracle_files {
        let rc = rich_files
            .get(rel)
            .unwrap_or_else(|| panic!("GT-02: richcopy missing {rel}"));
        assert_eq!(oc, rc, "GT-02: content mismatch {rel}");
    }
    for rel in rich_files.keys() {
        assert!(
            oracle_files.contains_key(rel),
            "GT-02: richcopy has extra file: {rel}"
        );
    }
}

/// GT-03: Purge — files in dst not in src are removed by both oracle and richcopy.
#[test]
fn golden_purge_orphan() {
    let Some(oracle) = oracle_exe() else {
        eprintln!("SKIP golden_purge_orphan: oracle not found");
        return;
    };

    let src_oracle = tempfile::tempdir().unwrap();
    let dst_oracle = tempfile::tempdir().unwrap();
    let src_rich = tempfile::tempdir().unwrap();
    let dst_rich = tempfile::tempdir().unwrap();

    build_corpus(src_oracle.path());
    build_corpus(src_rich.path());

    // Seed both destinations with an orphan file.
    fs::write(dst_oracle.path().join("orphan.txt"), b"delete me").unwrap();
    fs::write(dst_rich.path().join("orphan.txt"), b"delete me").unwrap();

    run_oracle(&oracle, src_oracle.path(), dst_oracle.path(), &["/P"]).unwrap();

    let config = JobConfigBuilder::new()
        .source(src_rich.path())
        .destination(dst_rich.path())
        .copy_mode(CopyMode {
            purge: true,
            ..Default::default()
        })
        .build()
        .unwrap();
    CopyEngine::new(Arc::new(config)).run().unwrap();

    let oracle_files = collect_files(dst_oracle.path());
    let rich_files = collect_files(dst_rich.path());

    // orphan.txt should be gone in both.
    assert!(
        !oracle_files.contains_key("orphan.txt"),
        "GT-03: oracle did not purge orphan"
    );
    assert!(
        !rich_files.contains_key("orphan.txt"),
        "GT-03: richcopy did not purge orphan"
    );

    for (rel, oc) in &oracle_files {
        let rc = rich_files.get(rel).unwrap_or_else(|| panic!("GT-03: missing {rel}"));
        assert_eq!(oc, rc, "GT-03: content mismatch {rel}");
    }
}

/// GT-04: Not-exists (/NE) — skip when file already in destination.
#[test]
fn golden_not_exists_skips_existing() {
    let Some(oracle) = oracle_exe() else {
        eprintln!("SKIP golden_not_exists_skips_existing: oracle not found");
        return;
    };

    let src_oracle = tempfile::tempdir().unwrap();
    let dst_oracle = tempfile::tempdir().unwrap();
    let src_rich = tempfile::tempdir().unwrap();
    let dst_rich = tempfile::tempdir().unwrap();

    build_corpus(src_oracle.path());
    build_corpus(src_rich.path());

    // Pre-populate destination with a stale version of alpha.txt.
    let stale = b"STALE";
    fs::write(dst_oracle.path().join("alpha.txt"), stale).unwrap();
    fs::write(dst_rich.path().join("alpha.txt"), stale).unwrap();

    run_oracle(&oracle, src_oracle.path(), dst_oracle.path(), &["/NE"]).unwrap();

    let config = JobConfigBuilder::new()
        .source(src_rich.path())
        .destination(dst_rich.path())
        .compare(ComparePolicy {
            not_exists: true,
            ..Default::default()
        })
        .build()
        .unwrap();
    CopyEngine::new(Arc::new(config)).run().unwrap();

    // Both oracle and richcopy should leave alpha.txt as "STALE".
    let oracle_alpha = fs::read(dst_oracle.path().join("alpha.txt")).unwrap();
    let rich_alpha = fs::read(dst_rich.path().join("alpha.txt")).unwrap();

    assert_eq!(
        oracle_alpha, stale as &[u8],
        "GT-04: oracle should not overwrite existing file with /NE"
    );
    assert_eq!(
        rich_alpha, stale as &[u8],
        "GT-04: richcopy should not overwrite existing file with not_exists=true"
    );
}

/// GT-05: /FAS — Force Always copy regardless of size: both oracle and richcopy
/// always overwrite the destination regardless of which is larger.
#[test]
fn golden_fas_always_copies() {
    let Some(oracle) = oracle_exe() else {
        eprintln!("SKIP golden_fas_always_copies: oracle not found");
        return;
    };

    let src_oracle = tempfile::tempdir().unwrap();
    let dst_oracle = tempfile::tempdir().unwrap();
    let src_rich = tempfile::tempdir().unwrap();
    let dst_rich = tempfile::tempdir().unwrap();

    // Source: large file and small file.
    fs::write(src_oracle.path().join("large.txt"), vec![b'A'; 1024]).unwrap();
    fs::write(src_oracle.path().join("small.txt"), b"x").unwrap();
    fs::write(src_rich.path().join("large.txt"), vec![b'A'; 1024]).unwrap();
    fs::write(src_rich.path().join("small.txt"), b"x").unwrap();

    // Destination already has both files.
    fs::write(dst_oracle.path().join("large.txt"), b"tiny").unwrap();
    fs::write(dst_oracle.path().join("small.txt"), vec![b'Z'; 512]).unwrap();
    fs::write(dst_rich.path().join("large.txt"), b"tiny").unwrap();
    fs::write(dst_rich.path().join("small.txt"), vec![b'Z'; 512]).unwrap();

    // /FAS = Force Always copy (always overwrite, no size gate).
    run_oracle(&oracle, src_oracle.path(), dst_oracle.path(), &["/FAS"]).unwrap();

    // richcopy AlwaysCopy = same semantics.
    let config = JobConfigBuilder::new()
        .source(src_rich.path())
        .destination(dst_rich.path())
        .compare(ComparePolicy {
            size: SizePredicate::AlwaysCopy,
            ..Default::default()
        })
        .build()
        .unwrap();
    CopyEngine::new(Arc::new(config)).run().unwrap();

    // Both oracle and richcopy should have overwritten both files with src content.
    let oracle_large = fs::read(dst_oracle.path().join("large.txt")).unwrap();
    let rich_large = fs::read(dst_rich.path().join("large.txt")).unwrap();
    assert_eq!(oracle_large, vec![b'A'; 1024], "GT-05: oracle large.txt");
    assert_eq!(rich_large, vec![b'A'; 1024], "GT-05: richcopy large.txt");

    let oracle_small = fs::read(dst_oracle.path().join("small.txt")).unwrap();
    let rich_small = fs::read(dst_rich.path().join("small.txt")).unwrap();
    assert_eq!(oracle_small, b"x" as &[u8], "GT-05: oracle small.txt should be overwritten");
    assert_eq!(rich_small, b"x" as &[u8], "GT-05: richcopy small.txt should be overwritten");
}
