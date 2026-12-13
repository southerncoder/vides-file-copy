//! Cancel reaches every wait.

mod common;

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::*;
use videscopy_domain::policy::{CopyMode, ErrorPolicy, SchedulingPolicy};

fn cancel_soon(engine: &videscopy_engine::CopyEngine) {
    let control = engine.control();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        control.cancel();
    });
}

#[test]
fn cancel_interrupts_delayed_start() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    let later = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64 + 20;
    let cfg = job(&[&src], &dst, CopyMode::default())
        .scheduling(SchedulingPolicy { start_after: Some(later), ..Default::default() })
        .build()
        .unwrap();

    let engine = engine(cfg);
    cancel_soon(&engine);
    let started = Instant::now();
    let result = engine.run().unwrap();

    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(result.cancelled && !result.is_success());
    assert!(!dst.join("a.txt").exists());
}

#[test]
fn cancel_interrupts_retry_wait() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    let cfg = job(&[&src], &dst, CopyMode::default())
        .error(ErrorPolicy { retry_count: 3, retry_interval_secs: 20, ..Default::default() })
        .build()
        .unwrap();

    let engine = faulty(cfg, Fault::Transient("a.txt"));
    cancel_soon(&engine);
    let started = Instant::now();
    engine.run().unwrap();

    assert!(started.elapsed() < Duration::from_secs(5));
}
