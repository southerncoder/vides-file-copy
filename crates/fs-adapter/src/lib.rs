//! videscopy-fs-adapter: platform-specific filesystem operations.
//!
//! The `FilesystemAdapter` trait is the single abstraction boundary between
//! the execution engine and the OS. Platform implementations live in
//! sub-modules.

pub mod adapter;
pub mod copy;
pub mod error;
pub mod priority;
pub mod walk;
#[cfg(windows)]
mod security;
#[cfg(windows)]
mod windows_copy;

pub use adapter::{BlockHook, CopyOptions, FilesystemAdapter, LocalAdapter, file_attributes};
pub use error::FsError;
pub use walk::WalkEntry;

