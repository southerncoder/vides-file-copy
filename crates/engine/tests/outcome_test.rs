//! A job only succeeded if every file copied and every verify passed.

use videscopy_engine::EngineResult;
use videscopy_verify_log::verify::VerifyResult;

fn result(files_failed: u64, verify_failed: Option<u64>) -> EngineResult {
    EngineResult {
        files_copied: 1,
        files_skipped: 0,
        files_failed,
        bytes_copied: 1,
        verify: verify_failed.map(|n| VerifyResult { files_failed: n, ..Default::default() }),
        files_purged: 0,
        purge_refused: None,
        cancelled: false,
    }
}

#[test]
fn verify_mismatches_and_failed_files_are_not_success() {
    assert!(result(0, None).is_success());
    assert!(result(0, Some(0)).is_success());
    assert!(!result(1, None).is_success());
    assert!(!result(0, Some(1)).is_success());
}
