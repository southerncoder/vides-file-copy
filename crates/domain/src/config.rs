use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::policy::{
    CollisionPolicy, ComparePolicy, CancellationPolicy, ConcurrencyPolicy, CopyMode, ErrorPolicy,
    FilterPolicy, LoggingPolicy, MetadataPolicy, NetworkPolicy, PurgePolicy, SchedulingPolicy, VerifyPolicy,
};

/// Schema version embedded in every serialized profile.
pub const SCHEMA_VERSION: u32 = 1;

/// Immutable job configuration. Constructed via [`JobConfigBuilder`] and then
/// shared as `Arc<JobConfig>` across all worker threads.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobConfig {
    pub schema_version: u32,
    /// All source directory paths for this job.
    pub sources: Vec<PathBuf>,
    /// Destination directory.
    pub destination: PathBuf,
    pub copy_mode: CopyMode,
    pub compare: ComparePolicy,
    pub filter: FilterPolicy,
    pub metadata: MetadataPolicy,
    pub concurrency: ConcurrencyPolicy,
    pub error: ErrorPolicy,
    pub scheduling: SchedulingPolicy,
    pub logging: LoggingPolicy,
    pub network: NetworkPolicy,
    pub verify: VerifyPolicy,
    pub collision: CollisionPolicy,
    /// ENH-07 — cancellation cleanup policy
    #[serde(default)]
    pub cancellation: CancellationPolicy,
    /// ENH-04 — dry-run: plan but do not execute
    pub dry_run: bool,
    #[serde(default)]
    pub purge: PurgePolicy,
}

impl JobConfig {
    /// The command lines this job would run, for showing before consent.
    pub fn hook_commands(&self) -> Vec<String> {
        let scheduling = &self.scheduling;
        [&scheduling.pre_copy_command, &scheduling.post_copy_command]
            .into_iter()
            .flatten()
            .map(|hook| {
                let mut line = hook.executable.clone();
                for arg in &hook.args {
                    line.push(' ');
                    line.push_str(arg);
                }
                line
            })
            .collect()
    }

    /// Wrap in an Arc for shared ownership across threads.
    pub fn into_arc(self) -> Arc<Self> {
        Arc::new(self)
    }
}

/// Builder for [`JobConfig`].  All setters return `&mut Self` for chaining.
#[derive(Debug, Default)]
pub struct JobConfigBuilder {
    sources: Vec<PathBuf>,
    destination: Option<PathBuf>,
    copy_mode: CopyMode,
    compare: ComparePolicy,
    filter: FilterPolicy,
    metadata: MetadataPolicy,
    concurrency: ConcurrencyPolicy,
    error: ErrorPolicy,
    scheduling: SchedulingPolicy,
    logging: LoggingPolicy,
    network: NetworkPolicy,
    verify: VerifyPolicy,
    collision: CollisionPolicy,
    cancellation: CancellationPolicy,
    dry_run: bool,
    purge: PurgePolicy,
}

impl JobConfigBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn source(mut self, path: impl Into<PathBuf>) -> Self {
        self.sources.push(path.into());
        self
    }

    pub fn destination(mut self, path: impl Into<PathBuf>) -> Self {
        self.destination = Some(path.into());
        self
    }

    pub fn copy_mode(mut self, mode: CopyMode) -> Self {
        self.copy_mode = mode;
        self
    }

    pub fn compare(mut self, policy: ComparePolicy) -> Self {
        self.compare = policy;
        self
    }

    pub fn filter(mut self, policy: FilterPolicy) -> Self {
        self.filter = policy;
        self
    }

    pub fn metadata(mut self, policy: MetadataPolicy) -> Self {
        self.metadata = policy;
        self
    }

    pub fn concurrency(mut self, policy: ConcurrencyPolicy) -> Self {
        self.concurrency = policy;
        self
    }

    pub fn error(mut self, policy: ErrorPolicy) -> Self {
        self.error = policy;
        self
    }

    pub fn scheduling(mut self, policy: SchedulingPolicy) -> Self {
        self.scheduling = policy;
        self
    }

    pub fn logging(mut self, policy: LoggingPolicy) -> Self {
        self.logging = policy;
        self
    }

    pub fn network(mut self, policy: NetworkPolicy) -> Self {
        self.network = policy;
        self
    }

    pub fn verify(mut self, policy: VerifyPolicy) -> Self {
        self.verify = policy;
        self
    }

    pub fn collision(mut self, policy: CollisionPolicy) -> Self {
        self.collision = policy;
        self
    }

    pub fn cancellation(mut self, policy: CancellationPolicy) -> Self {
        self.cancellation = policy;
        self
    }

    pub fn dry_run(mut self, value: bool) -> Self {
        self.dry_run = value;
        self
    }

    /// Build and validate the config.
    pub fn purge(mut self, policy: PurgePolicy) -> Self {
        self.purge = policy;
        self
    }

    pub fn build(self) -> Result<JobConfig, String> {
        if self.sources.is_empty() {
            return Err("at least one source path is required".into());
        }
        let destination = self
            .destination
            .ok_or_else(|| "destination path is required".to_string())?;

        Ok(JobConfig {
            schema_version: SCHEMA_VERSION,
            sources: self.sources,
            destination,
            copy_mode: self.copy_mode,
            compare: self.compare,
            filter: self.filter,
            metadata: self.metadata,
            concurrency: self.concurrency,
            error: self.error,
            scheduling: self.scheduling,
            logging: self.logging,
            network: self.network,
            verify: self.verify,
            collision: self.collision,
            cancellation: self.cancellation,
            dry_run: self.dry_run,
            purge: self.purge,
        })
    }
}
