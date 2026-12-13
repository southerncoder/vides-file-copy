//! videscopy-domain: immutable value types for the RichCopy job model.
//!
//! All types derive Clone + Debug + serde::Serialize + serde::Deserialize.
//! JobConfig is constructed via JobConfigBuilder and frozen at job start.

pub mod config;
pub mod control;
pub mod error;
pub mod policy;
pub mod validate;

pub use config::{JobConfig, JobConfigBuilder};
pub use control::JobControl;
pub use error::{CopyError, DomainError, VerifyError};
pub use policy::{
    CancelCleanup, CancellationPolicy, CollisionPolicy, ComparePolicy, ConcurrencyPolicy,
    CopyMode, ErrorPolicy, FilterPolicy, HookCommand, LoggingPolicy, MetadataPolicy,
    NetworkPolicy, ProcessPriority, PurgePolicy, SchedulingPolicy, VerifyPolicy,
    validate_concurrency, validate_compare_policy,
};

