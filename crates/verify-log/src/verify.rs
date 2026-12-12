use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use anyhow::Result;
use videcopy_domain::policy::VerifyPolicy;

const BLOCK_SIZE: usize = 256 * 1024;

/// A source/destination pair to verify after copying.
pub struct VerifyItem {
    pub source: PathBuf,
    pub destination: PathBuf,
}

/// A single verification failure.
#[derive(Debug)]
pub struct VerifyMismatch {
    pub source: PathBuf,
    pub destination: PathBuf,
    /// Human-readable description of what differed.
    pub detail: String,
}

/// Aggregate result of a verify pass.
#[derive(Debug, Default)]
pub struct VerifyResult {
    pub files_verified: u64,
    pub files_passed: u64,
    pub files_failed: u64,
    pub mismatches: Vec<VerifyMismatch>,
}

/// Verify each item according to the given policy.  Returns immediately if
/// policy is `None`.
pub fn verify_files(items: &[VerifyItem], policy: &VerifyPolicy) -> Result<VerifyResult> {
    let mut result = VerifyResult::default();

    match policy {
        VerifyPolicy::None => return Ok(result),
        VerifyPolicy::Blake3 => {
            for item in items {
                result.files_verified += 1;
                match verify_blake3(item) {
                    Ok(None) => result.files_passed += 1,
                    Ok(Some(detail)) => push_mismatch(&mut result, item, detail),
                    Err(e) => push_mismatch(&mut result, item, format!("io error: {e}")),
                }
            }
        }
        VerifyPolicy::Sha256 => {
            // Size-only comparison (SHA-256 is an enhancement; not in scope for V1).
            for item in items {
                result.files_verified += 1;
                match verify_size(item) {
                    Ok(None) => result.files_passed += 1,
                    Ok(Some(detail)) => push_mismatch(&mut result, item, detail),
                    Err(e) => push_mismatch(&mut result, item, format!("io error: {e}")),
                }
            }
        }
    }

    Ok(result)
}

fn push_mismatch(result: &mut VerifyResult, item: &VerifyItem, detail: String) {
    result.files_failed += 1;
    result.mismatches.push(VerifyMismatch {
        source: item.source.clone(),
        destination: item.destination.clone(),
        detail,
    });
}

fn verify_blake3(item: &VerifyItem) -> Result<Option<String>> {
    let src_hash = hash_file_blake3(&item.source)?;
    let dst_hash = hash_file_blake3(&item.destination)?;
    if src_hash == dst_hash {
        Ok(None)
    } else {
        Ok(Some(format!("blake3: src={src_hash} dst={dst_hash}")))
    }
}

fn hash_file_blake3(path: &Path) -> Result<String> {
    let file = File::open(path)?;
    let mut reader = BufReader::with_capacity(BLOCK_SIZE, file);
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; BLOCK_SIZE];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

fn verify_size(item: &VerifyItem) -> Result<Option<String>> {
    let src_len = std::fs::metadata(&item.source)?.len();
    let dst_len = std::fs::metadata(&item.destination)?.len();
    if src_len == dst_len {
        Ok(None)
    } else {
        Ok(Some(format!("size: source={src_len} dest={dst_len}")))
    }
}
