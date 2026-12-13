use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use anyhow::Result;
use sha2::{Digest, Sha256};
use videscopy_domain::policy::VerifyPolicy;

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
            for item in items {
                result.files_verified += 1;
                match verify_sha256(item) {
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

/// `Some` when the source is a link: links match if they point to the same place.
fn verify_link(item: &VerifyItem) -> Option<Result<Option<String>>> {
    let is_link = std::fs::symlink_metadata(&item.source).is_ok_and(|m| m.file_type().is_symlink());
    is_link.then(|| {
        let src = std::fs::read_link(&item.source)?;
        let dst = std::fs::read_link(&item.destination)?;
        Ok((src != dst).then(|| "link targets differ".to_string()))
    })
}

fn verify_blake3(item: &VerifyItem) -> Result<Option<String>> {
    if let Some(result) = verify_link(item) {
        return result;
    }
    let src_hash = hash_file_blake3(&item.source)?;
    let dst_hash = hash_file_blake3(&item.destination)?;
    if src_hash == dst_hash {
        Ok(None)
    } else {
        Ok(Some(format!("blake3: src={src_hash} dst={dst_hash}")))
    }
}

fn hash_file_blake3(path: &Path) -> Result<String> {
    let file = open_for_verify(path)?;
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

fn verify_sha256(item: &VerifyItem) -> Result<Option<String>> {
    if let Some(result) = verify_link(item) {
        return result;
    }
    let src_hash = hash_file_sha256(&item.source)?;
    let dst_hash = hash_file_sha256(&item.destination)?;
    Ok((src_hash != dst_hash).then(|| format!("sha256: src={src_hash} dst={dst_hash}")))
}

fn hash_file_sha256(path: &Path) -> Result<String> {
    let mut file = open_for_verify(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; BLOCK_SIZE];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Open a file for verification, asking the OS to read it from disk rather
/// than from the pages just written. Windows keeps buffered reads: unbuffered
/// ones need sector-aligned buffers.
fn open_for_verify(path: &Path) -> std::io::Result<File> {
    let file = File::open(path)?;
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: the descriptor is open for the duration of the call.
        unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: the descriptor is open for the duration of the call.
        unsafe { libc::fcntl(file.as_raw_fd(), libc::F_NOCACHE, 1) };
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_detects_same_size_corruption() {
        let tmp = tempfile::tempdir().unwrap();
        let item = VerifyItem {
            source: tmp.path().join("a"),
            destination: tmp.path().join("b"),
        };
        std::fs::write(&item.source, "aaaa").unwrap();
        std::fs::write(&item.destination, "aaab").unwrap();

        let result = verify_files(&[item], &VerifyPolicy::Sha256).unwrap();

        assert_eq!(result.files_failed, 1);
        assert!(result.mismatches[0].detail.starts_with("sha256:"));
    }
}
