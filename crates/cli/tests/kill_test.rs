//! Killing the program mid-copy leaves the old file and the source whole.
#![cfg(unix)]

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

const CHUNK: usize = 1024 * 1024;
const CHUNKS: usize = 512;

fn videscopy(src: &Path, dst: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_videscopy"));
    command.arg("copy").arg(src).arg("--destination").arg(dst).args(["--move", "--quiet"]);
    command
}

fn partial_exists(dir: &Path) -> bool {
    fs::read_dir(dir)
        .unwrap()
        .flatten()
        .any(|e| e.file_name().to_string_lossy().starts_with(".vcpart-"))
}

fn is_the_new_file(path: &Path) -> bool {
    let bytes = fs::read(path).unwrap();
    bytes.len() == CHUNK * CHUNKS && bytes.iter().all(|&b| b == b'n')
}

#[test]
fn a_killed_copy_leaves_no_partial_file() {
    for _ in 0..5 {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        let mut file = fs::File::create(src.join("big")).unwrap();
        for _ in 0..CHUNKS {
            file.write_all(&vec![b'n'; CHUNK]).unwrap();
        }
        drop(file);
        fs::write(dst.join("big"), "old").unwrap();

        let mut child = videscopy(&src, &dst).spawn().unwrap();
        let started = Instant::now();
        while !partial_exists(&dst) {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "no copy started");
            std::thread::yield_now();
        }
        let _ = child.kill();
        child.wait().unwrap();

        // The partial file is still there only if the kill landed mid-copy.
        if !partial_exists(&dst) {
            continue;
        }
        assert_eq!(fs::read_to_string(dst.join("big")).unwrap(), "old");
        assert!(is_the_new_file(&src.join("big")), "the source changed");

        assert!(videscopy(&src, &dst).status().unwrap().success());
        assert!(is_the_new_file(&dst.join("big")));
        assert!(!src.join("big").exists());
        return;
    }
    panic!("no attempt was killed mid-copy");
}
