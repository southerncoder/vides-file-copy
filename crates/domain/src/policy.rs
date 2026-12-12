use serde::{Deserialize, Serialize};

// ─── Copy Mode ───────────────────────────────────────────────────────────────

/// Maps to F-COPY-01 … F-COPY-07.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CopyMode {
    /// /P — delete destination files absent from source.
    pub purge: bool,
    /// /M — delete source files after successful copy.
    pub move_files: bool,
    /// /C — consolidate multiple sources without per-source subdirectory.
    pub consolidate: bool,
    /// /V — verify all copied files against source after copy.
    pub verify_after_copy: bool,
    /// /NONE — create directory structure only; copy no files.
    pub dirs_only: bool,
    /// /PRP — enumerate all sources before starting copy for accurate totals.
    pub preprocess: bool,
}

impl Default for CopyMode {
    fn default() -> Self {
        Self {
            purge: false,
            move_files: false,
            consolidate: false,
            verify_after_copy: false,
            dirs_only: false,
            preprocess: false,
        }
    }
}

// ─── Compare Policy ──────────────────────────────────────────────────────────

/// Which timestamp field(s) to use with /TSS, /TSD, /TSU. Maps to F-CMP-10..12.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TimestampFields {
    /// /CCD
    pub creation: bool,
    /// /CLA
    pub last_access: bool,
    /// /CLW
    pub last_write: bool,
}

impl Default for TimestampFields {
    fn default() -> Self {
        Self {
            creation: false,
            last_access: false,
            last_write: true,
        }
    }
}

/// Timestamp compare predicate.  Maps to F-CMP-07 … F-CMP-09.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum TimestampPredicate {
    /// /TSS — skip if same
    #[default]
    SkipIfSame,
    /// /TSD — skip if different
    SkipIfDifferent,
    /// /TSU — copy if source is newer (update mode)
    SourceNewer,
}

/// Size compare predicate. Maps to F-CMP-03 … F-CMP-05.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum SizePredicate {
    /// /FSS — copy if sizes are the same (CHM: "Copy if it is same")
    SkipIfSame,
    /// /FSD — copy if sizes differ (CHM: "Copy if it is different")
    SkipIfDifferent,
    /// /FAS — copy if source is strictly larger than destination
    SourceLarger,
    /// Default — always copy regardless of size comparison
    #[default]
    AlwaysCopy,
}

/// Full compare policy.  Maps to F-CMP-* flags.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ComparePolicy {
    pub size: SizePredicate,
    pub timestamp: Option<TimestampPredicate>,
    pub timestamp_fields: TimestampFields,
    /// /FAD — copy if attributes differ
    pub attribute_different: bool,
    /// /CSSD — copy if security settings are the same
    pub security_same: bool,
    /// /CDSD — copy if security settings are different
    pub security_different: bool,
    /// /NE — copy only if destination does not exist
    pub not_exists: bool,
    /// /II — copy only if destination exists
    pub exists: bool,
    /// /O, /ALWS — force overwrite of read-only destination
    pub force_overwrite_readonly: bool,
    /// Modification times this many seconds apart count as the same; FAT and
    /// some network shares only keep two-second precision.
    #[serde(default = "default_tolerance")]
    pub timestamp_tolerance_secs: u32,
}

fn default_tolerance() -> u32 {
    2
}

impl Default for ComparePolicy {
    fn default() -> Self {
        Self {
            size: SizePredicate::AlwaysCopy,
            timestamp: None,
            timestamp_fields: TimestampFields::default(),
            attribute_different: false,
            security_same: false,
            security_different: false,
            not_exists: false,
            exists: false,
            force_overwrite_readonly: false,
            timestamp_tolerance_secs: default_tolerance(),
        }
    }
}

// ─── Filter Policy ───────────────────────────────────────────────────────────

/// Maps to F-FLT-07 … F-FLT-10. Windows file/directory attribute flags.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct AttributeFilter {
    pub readonly: bool,
    pub hidden: bool,
    pub system: bool,
    pub archive: bool,
    pub compressed: bool,
    pub not_indexed: bool,
    pub encrypted: bool,
    pub temporary: bool,
    pub offline: bool,
}

/// Maps to F-FLT-01 … F-FLT-10.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FilterPolicy {
    /// /FIF — include files matching these glob patterns
    pub include_files: Vec<String>,
    /// /FID — include directories matching these glob patterns
    pub include_dirs: Vec<String>,
    /// /FEF — exclude files matching these glob patterns
    pub exclude_files: Vec<String>,
    /// /FED — exclude directories matching these glob patterns
    pub exclude_dirs: Vec<String>,
    /// Attribute-based file inclusion (F-FLT-07)
    pub include_file_attrs: AttributeFilter,
    /// Attribute-based directory inclusion (F-FLT-08)
    pub include_dir_attrs: AttributeFilter,
    /// Attribute-based file exclusion (F-FLT-09)
    pub exclude_file_attrs: AttributeFilter,
    /// Attribute-based directory exclusion (F-FLT-10)
    pub exclude_dir_attrs: AttributeFilter,
    /// Include files after this date (F-FLT-05, GUI/profile only)
    pub include_after: Option<i64>,
    /// Include files before this date (F-FLT-05, GUI/profile only)
    pub include_before: Option<i64>,
    /// Exclude files after this date (F-FLT-06)
    pub exclude_after: Option<i64>,
    /// Exclude files before this date (F-FLT-06)
    pub exclude_before: Option<i64>,
}

impl Default for FilterPolicy {
    fn default() -> Self {
        Self {
            include_files: vec![],
            include_dirs: vec![],
            exclude_files: vec![],
            exclude_dirs: vec![],
            include_file_attrs: AttributeFilter::default(),
            include_dir_attrs: AttributeFilter::default(),
            exclude_file_attrs: AttributeFilter::default(),
            exclude_dir_attrs: AttributeFilter::default(),
            include_after: None,
            include_before: None,
            exclude_after: None,
            exclude_before: None,
        }
    }
}

// ─── Metadata Policy ─────────────────────────────────────────────────────────

/// Maps to F-META-03 … F-META-06. Which ACL/ownership fields to copy.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct SecurityCopyFields {
    /// /CSD — copy DACL
    pub dacl: bool,
    /// /CSG — copy group
    pub group: bool,
    /// /CSO — copy owner
    pub owner: bool,
    /// /CSS — copy SACL (requires SeSecurityPrivilege)
    pub sacl: bool,
}

/// Maps to F-META-08 and F-META-09. Attribute set/clear masks.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct AttributeMutation {
    pub set: AttributeFilter,
    pub clear: AttributeFilter,
}

/// Maps to F-META-01 … F-META-09.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MetadataPolicy {
    /// /CT — copy source timestamps to destination
    pub copy_timestamps: bool,
    /// /CA — copy source attributes to destination
    pub copy_attributes: bool,
    /// /CSA — copy security info; which fields governed by security_fields
    pub copy_security: bool,
    pub security_fields: SecurityCopyFields,
    /// /L + /SD — set specific date on destination instead of source date
    pub set_date: Option<i64>,
    /// /+R etc. set/clear attributes after copy
    pub attribute_mutation: AttributeMutation,
}

impl Default for MetadataPolicy {
    fn default() -> Self {
        Self {
            copy_timestamps: false,
            copy_attributes: false,
            copy_security: false,
            security_fields: SecurityCopyFields::default(),
            set_date: None,
            attribute_mutation: AttributeMutation::default(),
        }
    }
}

// ─── Concurrency Policy ──────────────────────────────────────────────────────

/// Maps to F-PERF-01 … F-PERF-08.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConcurrencyPolicy {
    /// /TD — number of files copied in parallel
    pub directory_copy_threads: u32,
    /// /TP — threads per single large file copy
    pub per_file_copy_threads: u32,
    /// /FC — I/O block size in bytes
    pub file_copy_block_size: u64,
    /// /TS — number of directory search threads
    pub search_threads: u32,
    /// /SC — bounded channel capacity (maps to RichCopy "search cache")
    pub search_cache_depth: usize,
    /// /NC — bypass OS cache (FILE_FLAG_NO_BUFFERING / O_DIRECT)
    pub no_system_cache: bool,
    /// /SZ — serialize all I/O to a single device (per-device semaphore)
    pub serialize_disk_access: bool,
    /// /PP — process priority (0=idle … 5=realtime)
    pub process_priority: ProcessPriority,
}

impl Default for ConcurrencyPolicy {
    fn default() -> Self {
        Self {
            directory_copy_threads: 4,
            per_file_copy_threads: 1,
            file_copy_block_size: 256 * 1024, // 256 KiB
            search_threads: 4,
            search_cache_depth: 256,
            no_system_cache: false,
            serialize_disk_access: false,
            process_priority: ProcessPriority::Normal,
        }
    }
}

/// Maps to F-PERF-08 /PP levels.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum ProcessPriority {
    Idle = 0,
    BelowNormal = 1,
    #[default]
    Normal = 2,
    AboveNormal = 3,
    High = 4,
    Realtime = 5,
}

// ─── Error / Retry Policy ────────────────────────────────────────────────────

/// Maps to F-ERR-01 … F-ERR-04.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ErrorPolicy {
    /// /R — total retries before stopping
    pub retry_count: u32,
    /// /RI — seconds between retries
    pub retry_interval_secs: u32,
    /// /CNF — suppress OS error dialogs
    pub suppress_error_dialogs: bool,
    /// OS error codes (e.g. Win32 or errno) that abort the entire job immediately
    /// instead of retrying. Empty means no codes are treated as fatal.
    #[serde(default)]
    pub fatal_error_codes: Vec<i32>,
}

impl Default for ErrorPolicy {
    fn default() -> Self {
        Self {
            retry_count: 3,
            retry_interval_secs: 5,
            suppress_error_dialogs: false,
            fatal_error_codes: Vec::new(),
        }
    }
}

// ─── Scheduling Policy ───────────────────────────────────────────────────────

/// Maps to F-SCHED-01 … F-SCHED-05.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct SchedulingPolicy {
    /// /T + /TM — delay start until this UTC datetime
    pub start_after: Option<i64>,
    /// /W — poll until source becomes available
    pub wait_for_source: bool,
    /// /XG — pre-copy hook command
    pub pre_copy_command: Option<HookCommand>,
    /// /XA — post-copy hook command
    pub post_copy_command: Option<HookCommand>,
}

/// A hook command with path and optional working directory. Maps to F-SCHED-03/04.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HookCommand {
    /// Absolute path to the executable — spawned directly, no shell.
    pub executable: String,
    pub args: Vec<String>,
}

// ─── Logging Policy ──────────────────────────────────────────────────────────

/// Maps to F-LOG-01 … F-LOG-07.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum LogMode {
    /// /QA
    #[default]
    Append,
    /// /QO
    Overwrite,
    /// /QN
    None,
}

/// Selectable log fields. Maps to F-LOG-07.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct LogFields {
    pub source_path: bool,         // /US
    pub dest_path: bool,           // /UD
    pub copied_files: bool,        // /UC
    pub purged_file_list: bool,    // /UPF
    pub purged_count: bool,        // /UPC
    pub purged_size: bool,         // /UPS
    pub copied_count: bool,        // /UFC
    pub copied_size: bool,         // /UCS
    pub source_file_count: bool,   // /USC
    pub source_size: bool,         // /USS
    pub source_dir_count: bool,    // /USD
    pub avg_performance: bool,     // /UPR
    pub elapsed_time: bool,        // /UET
    pub error_file: bool,          // /UE (separate error log)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LoggingPolicy {
    pub mode: LogMode,
    /// /QP — path to log file; None means stderr only
    pub log_file: Option<String>,
    pub fields: LogFields,
}

impl Default for LoggingPolicy {
    fn default() -> Self {
        Self {
            mode: LogMode::Append,
            log_file: None,
            fields: LogFields::default(),
        }
    }
}

// ─── Network Policy ──────────────────────────────────────────────────────────

/// Maps to F-NET-01 … F-NET-03.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct NetworkPolicy {
    /// /EA — FTP account username
    pub ftp_account: Option<String>,
    // Intentionally omitted: ftp_password (handled at runtime via secure storage, never persisted)
}

// ─── Verify Policy ───────────────────────────────────────────────────────────

/// How to verify copied files (ENH-01 + /V).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum VerifyPolicy {
    /// No verification beyond copy itself.
    #[default]
    None,
    /// BLAKE3 hash comparison (ENH-01).
    Blake3,
    /// SHA-256 for interoperability.
    Sha256,
}

// ─── Collision Policy ────────────────────────────────────────────────────────

/// What to do when consolidating sources with duplicate basenames. See KU-08.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum CollisionPolicy {
    /// Skip the later duplicate; log.
    #[default]
    Skip,
    /// Overwrite with the later file.
    Overwrite,
    /// Abort the entire job. (`Fail` is what older GUI profiles saved.)
    #[serde(alias = "Fail")]
    Abort,
/// Rename the later file with a numeric suffix.
    Rename,
}

// ─── Cancellation Policy ─────────────────────────────────────────────────────

/// What to do with already-copied destination files when a job is cancelled.
/// Maps to ENH-07.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum CancelCleanup {
    /// Leave copied files in place (default — safest, no risk of data loss).
    #[default]
    Leave,
    /// Delete destination files that were successfully copied during this job,
    /// effectively rolling back the partial copy.
    Delete,
}

/// Cancellation behaviour policy (ENH-07).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct CancellationPolicy {
    pub cleanup: CancelCleanup,
}

// ── Policy validation helpers ─────────────────────────────────────────────────

/// Validate the concurrency policy and return human-readable warning strings.
///
/// RichCopy emits a resource warning when `per_file_copy_threads > 1`
/// *and* `directory_copy_threads > 1`, because the product of the two values
/// gives the total number of concurrent I/O threads, which can overwhelm
/// spinning drives and network shares.
pub fn validate_concurrency(policy: &ConcurrencyPolicy) -> Vec<String> {
    let mut warnings = Vec::new();
    if policy.per_file_copy_threads > 1 && policy.directory_copy_threads > 1 {
        let total = policy.per_file_copy_threads * policy.directory_copy_threads;
        warnings.push(format!(
            "ResourceWarning: per_file_copy_threads ({}) × directory_copy_threads ({}) \
             = {} total I/O threads; this may saturate disk bandwidth",
            policy.per_file_copy_threads, policy.directory_copy_threads, total,
        ));
    }
    warnings
}

/// Validate the compare policy and return human-readable error strings.
///
/// A timestamp mode requires at least one timestamp field to be enabled.
pub fn validate_compare_policy(policy: &ComparePolicy) -> Vec<String> {
    let mut errors = Vec::new();
    if policy.timestamp.is_some() {
        let f = &policy.timestamp_fields;
        if !f.creation && !f.last_access && !f.last_write {
            errors.push(
                "Invalid ComparePolicy: a timestamp mode is set but no timestamp field \
                 is selected (at least one of creation, last_access, last_write must be true)"
                    .to_string(),
            );
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── Phase 8 (#8.11) — ConcurrencyPolicy validation ────────────────────────

    #[test]
    fn concurrency_warns_when_both_thread_counts_greater_than_one() {
        let policy = ConcurrencyPolicy {
            per_file_copy_threads:  2,
            directory_copy_threads: 3,
            ..Default::default()
        };
        let warnings = validate_concurrency(&policy);
        assert!(!warnings.is_empty(), "expected a ResourceWarning");
        assert!(warnings[0].contains("ResourceWarning"), "{}", warnings[0]);
    }

    #[test]
    fn concurrency_no_warning_when_file_threads_is_one() {
        let policy = ConcurrencyPolicy {
            per_file_copy_threads:  1,
            directory_copy_threads: 3,
            ..Default::default()
        };
        assert!(validate_concurrency(&policy).is_empty());
    }

    // ── Phase 8 (#8.12) — ComparePolicy timestamp validation ──────────────────

    #[test]
    fn timestamp_mode_set_but_no_fields_is_an_error() {
        let policy = ComparePolicy {
            timestamp: Some(TimestampPredicate::SkipIfDifferent),
            timestamp_fields: TimestampFields {
                creation: false, last_access: false, last_write: false,
            },
            ..Default::default()
        };
        let errors = validate_compare_policy(&policy);
        assert!(!errors.is_empty(), "should have validation error");
    }

    #[test]
    fn timestamp_mode_none_with_fields_set_is_valid() {
        // Fields are ignored when mode is None — no error expected.
        let policy = ComparePolicy {
            timestamp: None,
            timestamp_fields: TimestampFields {
                creation: false, last_access: false, last_write: true,
            },
            ..Default::default()
        };
        assert!(validate_compare_policy(&policy).is_empty());
    }

    #[test]
    fn timestamp_mode_set_with_at_least_one_field_is_valid() {
        let policy = ComparePolicy {
            timestamp: Some(TimestampPredicate::SourceNewer),
            timestamp_fields: TimestampFields {
                creation: false, last_access: false, last_write: true,
            },
            ..Default::default()
        };
        assert!(validate_compare_policy(&policy).is_empty());
    }
}

/// How `purge` removes files the source no longer has.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct PurgePolicy {
    /// Delete outright instead of moving into the quarantine folder.
    pub permanent: bool,
    /// Refuse to remove more than this share of the destination. 100 = no limit.
    pub max_percent: u8,
}

impl Default for PurgePolicy {
    fn default() -> Self {
        Self { permanent: false, max_percent: 50 }
    }
}
