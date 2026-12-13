//! Properties that must hold for any pair of trees, whatever fails to copy.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use common::*;
use proptest::prelude::*;
use proptest::sample::select;
use videscopy_domain::config::JobConfig;
use videscopy_domain::policy::{CopyMode, ErrorPolicy, PurgePolicy};
use videscopy_engine::CopyEngine;

const NAMES: [&str; 3] = ["x", "y", "z"];

/// Relative path to contents. Names come from a small pool so that the source
/// and destination often hold the same path.
type Tree = BTreeMap<String, Vec<u8>>;

fn tree() -> impl Strategy<Value = Tree> {
    let path = (select(vec!["", "d/", "d/e/", "e/"]), select(NAMES.to_vec()))
        .prop_map(|(dir, name)| format!("{dir}{name}"));
    prop::collection::btree_map(path, prop::collection::vec(any::<u8>(), 0..64), 0..12)
}

/// At most one file name whose copies all fail.
fn fault() -> impl Strategy<Value = Option<&'static str>> {
    prop::option::of(select(NAMES.to_vec()))
}

struct Trees {
    _tmp: tempfile::TempDir,
    src: PathBuf,
    dst: PathBuf,
}

fn lay_out(source: &Tree, destination: &Tree) -> Trees {
    let tmp = tempfile::tempdir().unwrap();
    let (src, dst) = (tmp.path().join("src"), tmp.path().join("dst"));
    for (root, tree) in [(&src, source), (&dst, destination)] {
        fs::create_dir_all(root).unwrap();
        for (path, bytes) in tree {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
    }
    Trees { _tmp: tmp, src, dst }
}

fn config(t: &Trees, mode: CopyMode) -> JobConfig {
    job(&[&t.src], &t.dst, mode)
        .error(ErrorPolicy { retry_count: 0, ..Default::default() })
        .purge(PurgePolicy { permanent: false, max_percent: 100 })
        .build()
        .unwrap()
}

fn build(config: JobConfig, failing: Option<&'static str>) -> CopyEngine {
    match failing {
        Some(name) => faulty(config, Fault::FailCopy(name)),
        None => engine(config),
    }
}

fn holds(path: &Path, bytes: &[u8]) -> bool {
    fs::read(path).is_ok_and(|found| found == bytes)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn move_never_loses_the_only_copy(source in tree(), destination in tree(), failing in fault()) {
        let t = lay_out(&source, &destination);
        let mode = CopyMode { move_files: true, ..Default::default() };

        build(config(&t, mode), failing).run().unwrap();

        for (path, bytes) in &source {
            prop_assert!(
                holds(&t.src.join(path), bytes) || holds(&t.dst.join(path), bytes),
                "lost {path}"
            );
        }
    }

    #[test]
    fn purge_keeps_everything_recoverable(
        source in tree(), destination in tree(), failing in fault()
    ) {
        let t = lay_out(&source, &destination);

        build(config(&t, purge()), failing).run().unwrap();

        let trash = t.dst.join(".videscopy-trash");
        let runs: Vec<PathBuf> = fs::read_dir(&trash)
            .map(|entries| entries.map(|e| e.unwrap().path()).collect())
            .unwrap_or_default();
        for (path, bytes) in destination.iter().filter(|(path, _)| !source.contains_key(*path)) {
            prop_assert!(
                holds(&t.dst.join(path), bytes) || runs.iter().any(|r| holds(&r.join(path), bytes)),
                "lost {path}"
            );
        }
    }

    #[test]
    fn copy_twice_is_stable(source in tree(), destination in tree()) {
        let t = lay_out(&source, &destination);

        prop_assert!(build(config(&t, CopyMode::default()), None).run().unwrap().is_success());
        for (path, bytes) in &source {
            prop_assert!(holds(&t.dst.join(path), bytes), "not copied: {path}");
        }
        let first = snapshot(&t.dst);

        prop_assert!(build(config(&t, CopyMode::default()), None).run().unwrap().is_success());
        prop_assert_eq!(snapshot(&t.dst), first);
    }
}
