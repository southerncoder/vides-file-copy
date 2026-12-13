#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use crossbeam_channel::Sender;
use videscopy_domain::JobControl;
use videscopy_domain::config::{JobConfig, JobConfigBuilder};
use videscopy_domain::policy::CopyMode;
use videscopy_engine::CopyEngine;
use videscopy_fs_adapter::{CopyOptions, FilesystemAdapter, FsError, LocalAdapter, WalkEntry};

pub fn write(path: impl AsRef<Path>, content: &str) {
    fs::create_dir_all(path.as_ref().parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

pub fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

/// Everything under a folder, links recorded and never followed.
#[derive(Debug, PartialEq)]
pub enum Snap {
    Dir,
    File(Vec<u8>),
    Link(PathBuf),
}

pub fn snapshot(root: &Path) -> BTreeMap<PathBuf, Snap> {
    fn visit(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Snap>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let (path, kind) = (entry.path(), entry.file_type().unwrap());
            let name = path.strip_prefix(root).unwrap().to_path_buf();
            if kind.is_symlink() {
                out.insert(name, Snap::Link(fs::read_link(&path).unwrap()));
            } else if kind.is_dir() {
                out.insert(name, Snap::Dir);
                visit(root, &path, out);
            } else {
                out.insert(name, Snap::File(fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    visit(root, root, &mut out);
    out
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
    /// Fail with an OS error code.
    FailWithCode(&'static str, i32),
    /// Another thread cancels the job just as this copy fails.
    CancelThenFail(&'static str, Arc<OnceLock<Arc<JobControl>>>),
    /// The job is cancelled and the copy is abandoned.
    Interrupt(&'static str, Arc<OnceLock<Arc<JobControl>>>),
    /// An error worth retrying.
    Transient(&'static str),
    /// Report success after writing the wrong bytes.
    Corrupt(&'static str),
    /// Copy this file, then cancel the job.
    CancelAfter(&'static str, Arc<OnceLock<Arc<JobControl>>>),
    /// While copying a file, change the time of the source copied before it.
    TouchPrevious(Mutex<Option<PathBuf>>),
}

pub struct FaultAdapter {
    inner: LocalAdapter,
    fault: Fault,
}

impl FilesystemAdapter for FaultAdapter {
    fn copy_file(&self, src: &Path, dst: &Path, options: &CopyOptions) -> Result<u64, FsError> {
        let name = src.file_name().unwrap().to_string_lossy();
        match &self.fault {
            Fault::FailCopy(n) if name == *n => {
                Err(FsError::io(dst.display(), std::io::Error::other("injected")))
            }
            Fault::FailWithCode(n, code) if name == *n => {
                Err(FsError::io(dst.display(), std::io::Error::from_raw_os_error(*code)))
            }
            Fault::CancelThenFail(n, control) if name == *n => {
                control.get().expect("control is set before run").cancel();
                Err(FsError::io(dst.display(), std::io::Error::other("injected")))
            }
            Fault::Interrupt(n, control) if name == *n => {
                control.get().expect("control is set before run").cancel();
                Err(FsError::Cancelled)
            }
            Fault::PanicCopy(n) if name == *n => panic!("injected panic"),
            Fault::Transient(n) if name == *n => {
                let busy = std::io::Error::from(std::io::ErrorKind::WouldBlock);
                Err(FsError::io(dst.display(), busy))
            }
            Fault::Corrupt(n) if name == *n => {
                let len = fs::metadata(src).unwrap().len() as usize;
                fs::create_dir_all(dst.parent().unwrap()).unwrap();
                fs::write(dst, vec![b'!'; len]).unwrap();
                Ok(len as u64)
            }
            Fault::CancelAfter(n, control) if name == *n => {
                let copied = self.inner.copy_file(src, dst, options);
                control.get().expect("control is set before run").cancel();
                copied
            }
            Fault::TouchPrevious(previous) => {
                if let Some(previous) = previous.lock().unwrap().replace(src.to_path_buf()) {
                    let file = fs::File::options().write(true).open(previous).unwrap();
                    file.set_modified(std::time::SystemTime::UNIX_EPOCH).unwrap();
                }
                self.inner.copy_file(src, dst, options)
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
