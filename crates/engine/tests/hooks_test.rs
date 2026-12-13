//! A dry run changes nothing, hooks included.

mod common;

use common::*;
use videscopy_domain::policy::{CopyMode, HookCommand, SchedulingPolicy};

#[test]
fn dry_run_runs_no_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    write(src.join("a.txt"), "a");
    let marker = tmp.path().join("ran");
    let hook = |name: &str| {
        #[cfg(windows)]
        let (executable, args) = ("cmd", vec!["/C".into(), "mkdir".into()]);
        #[cfg(not(windows))]
        let (executable, args) = ("mkdir", Vec::<String>::new());
        let mut args = args;
        args.push(format!("{}-{name}", marker.display()));
        Some(HookCommand { executable: executable.into(), args })
    };
    let cfg = job(&[&src], &dst, CopyMode::default())
        .scheduling(SchedulingPolicy {
            pre_copy_command: hook("pre"),
            post_copy_command: hook("post"),
            ..Default::default()
        })
        .dry_run(true)
        .build()
        .unwrap();

    engine(cfg).run().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));

    assert!(!tmp.path().join("ran-pre").exists());
    assert!(!tmp.path().join("ran-post").exists());
}

#[test]
fn a_refused_job_runs_no_hook() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write(src.join("a.txt"), "a");
    let marker = tmp.path().join("ran");
    #[cfg(windows)]
    let (executable, mut args) = ("cmd", vec!["/C".to_string(), "mkdir".to_string()]);
    #[cfg(not(windows))]
    let (executable, mut args) = ("mkdir", Vec::<String>::new());
    args.push(marker.display().to_string());
    let cfg = job(&[&src], &src.join("inside"), CopyMode::default())
        .scheduling(SchedulingPolicy {
            pre_copy_command: Some(HookCommand { executable: executable.into(), args }),
            ..Default::default()
        })
        .build()
        .unwrap();

    assert!(engine(cfg).run().is_err());
    assert!(!marker.exists());
}
