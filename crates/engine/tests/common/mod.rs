#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crossbeam_channel::Sender;
use videcopy_domain::config::{JobConfig, JobConfigBuilder};
use videcopy_domain::policy::CopyMode;
use videcopy_engine::CopyEngine;
use videcopy_fs_adapter::{CopyOptions, FilesystemAdapter, FsError, LocalAdapter, WalkEntry};

pub fn write(path: impl AsRef<Path>, content: &str) {
    fs::create_dir_all(path.as_ref().parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

pub fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

pub fn job(sources: &[&Path], dst: &Path, mode: CopyMode) -> JobConfigBuilder {
    let mut builder = JobConfigBuilder::new().destination(dst).copy_mode(mode);
    for source in sources {
        builder = builder.source(*source);
    }
    builder
}

pub fn engine(config: JobConfig) -> CopyEngine {
    CopyEngine::new(config.into_arc())
}

pub fn purge() -> CopyMode {
    CopyMode { purge: true, ..Default::default() }
}

/// What goes wrong, keyed on the source file name.
pub enum Fault {
    FailCopy(&'static str),
    PanicCopy(&'static str),
    /// An error worth retrying.
    Transient(&'static str),
    /// Report success after writing the wrong bytes.
    Corrupt(&'static str),
}

pub struct FaultAdapter {
    inner: LocalAdapter,
    fault: Fault,
}

impl FilesystemAdapter for FaultAdapter {
    fn copy_file(&self, src: &Path, dst: &Path, options: &CopyOptions) -> Result<u64, FsError> {
        let name = src.file_name().unwrap().to_string_lossy();
        match self.fault {
            Fault::FailCopy(n) if name == n => {
                Err(FsError::io(dst.display(), std::io::Error::other("injected")))
            }
            Fault::PanicCopy(n) if name == n => panic!("injected panic"),
            Fault::Transient(n) if name == n => {
                let busy = std::io::Error::from(std::io::ErrorKind::WouldBlock);
                Err(FsError::io(dst.display(), busy))
            }
            Fault::Corrupt(n) if name == n => {
                let len = fs::metadata(src).unwrap().len() as usize;
                fs::create_dir_all(dst.parent().unwrap()).unwrap();
                fs::write(dst, vec![b'!'; len]).unwrap();
                Ok(len as u64)
            }
            _ => self.inner.copy_file(src, dst, options),
        }
    }

    fn delete_file(&self, path: &Path) -> Result<(), FsError> {
        self.inner.delete_file(path)
    }

    fn create_dir_all(&self, path: &Path) -> Result<(), FsError> {
        self.inner.create_dir_all(path)
    }

    fn walk(
        &self,
        root: &Path,
        tx: Sender<WalkEntry>,
        descend: &dyn Fn(&WalkEntry) -> bool,
    ) -> Result<Vec<PathBuf>, FsError> {
        self.inner.walk(root, tx, descend)
    }
}

pub fn faulty(config: JobConfig, fault: Fault) -> CopyEngine {
    let config = config.into_arc();
    let inner = LocalAdapter::new(Arc::clone(&config));
    CopyEngine::with_adapter(config, Arc::new(FaultAdapter { inner, fault }))
}
