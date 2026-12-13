use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;

use videscopy_domain::PurgePolicy;
use videscopy_domain::config::{JobConfig, JobConfigBuilder};
use videscopy_domain::policy::{
    AttributeFilter, AttributeMutation, CancelCleanup, CancellationPolicy, CollisionPolicy,
    ComparePolicy, ConcurrencyPolicy, CopyMode, ErrorPolicy, FilterPolicy, HookCommand, LogFields,
    LogMode, LoggingPolicy, MetadataPolicy, ProcessPriority, SchedulingPolicy, SecurityCopyFields,
    SizePredicate, TimestampFields, TimestampPredicate, VerifyPolicy,
};

/// VidesCopy — high-performance parallel file copy utility.
#[derive(Debug, Parser)]
#[command(version, about, long_about = None)]
pub struct Cli {
    /// Source directory path(s). At least one required.
    #[arg(required = true)]
    pub sources: Vec<PathBuf>,

    /// Destination directory.
    #[arg(short = 'd', long)]
    pub destination: PathBuf,

    // ── Copy Mode ─────────────────────────────────────────────────────────
    /// /P — purge: delete destination files absent from source.
    #[arg(long = "purge", short = 'P')]
    pub purge: bool,

    /// /M — move: delete source files after successful copy.
    #[arg(long = "move", short = 'M')]
    pub move_files: bool,

    /// /C — consolidate multiple sources without per-source subdirectory.
    #[arg(long = "consolidate", short = 'C')]
    pub consolidate: bool,

    /// Delete purged files outright instead of keeping them in .videscopy-trash.
    #[arg(long = "purge-permanently")]
    pub purge_permanently: bool,

    /// Refuse to purge more than this percentage of the destination (100 = no limit; an empty source is always refused).
    #[arg(long = "max-purge-percent", default_value_t = 50,
          value_parser = clap::value_parser!(u8).range(0..=100))]
    pub max_purge_percent: u8,

    /// Modification times this many seconds apart count as the same.
    #[arg(long = "ts-tolerance", default_value_t = 2)]
    pub ts_tolerance: u32,

    /// /V — verify all copied files against source after copy.
    /// Windows may answer from its file cache rather than re-reading the disk.
    #[arg(long = "verify")]
    pub verify: bool,

    /// /NONE — create directory structure only; copy no files.
    #[arg(long = "dirs-only")]
    pub dirs_only: bool,

    /// /PRP — preprocess: enumerate all sources before copying.
    #[arg(long = "preprocess")]
    pub preprocess: bool,

    // ── Filters ──────────────────────────────────────────────────────────
    /// /FIF — include files by glob pattern. Repeat for multiple patterns.
    #[arg(long = "include-files", value_name = "PATTERN")]
    pub include_files: Vec<String>,

    /// /FID — include directories by glob pattern.
    #[arg(long = "include-dirs", value_name = "PATTERN")]
    pub include_dirs: Vec<String>,

    /// /FEF — exclude files by glob pattern.
    #[arg(long = "exclude-files", value_name = "PATTERN")]
    pub exclude_files: Vec<String>,

    /// /FED — exclude directories by glob pattern.
    #[arg(long = "exclude-dirs", value_name = "PATTERN")]
    pub exclude_dirs: Vec<String>,

    // ── Metadata ─────────────────────────────────────────────────────────
    /// /CT — copy timestamps from source to destination.
    #[arg(long = "copy-timestamps")]
    pub copy_timestamps: bool,

    /// /CA — copy file attributes from source to destination.
    #[arg(long = "copy-attrs")]
    pub copy_attrs: bool,

    // ── Performance ──────────────────────────────────────────────────────
    /// /TD — number of files to copy in parallel (default: 4).
    #[arg(long = "threads", value_name = "N", default_value = "4")]
    pub threads: u32,

    /// /FC — I/O block size in bytes (default: 262144 = 256 KiB).
    #[arg(long = "block-size", value_name = "BYTES", default_value = "262144")]
    pub block_size: u64,

    /// /SC — search-to-copy channel capacity (default: 256).
    #[arg(long = "queue-depth", value_name = "N", default_value = "256")]
    pub queue_depth: usize,

    /// /PP — process priority: idle|below-normal|normal|above-normal|high|realtime (or 0–5).
    #[arg(long = "priority", value_name = "LEVEL", default_value = "normal",
          value_parser = parse_priority)]
    pub priority: ProcessPriority,

    /// /NC — disable OS page cache (O_DIRECT / FILE_FLAG_NO_BUFFERING).
    #[arg(long = "no-cache")]
    pub no_cache: bool,

    /// /TS — number of directory search / walk threads (default: 4).
    #[arg(long = "search-threads", value_name = "N", default_value = "4")]
    pub search_threads: u32,

    /// /TP — threads per single large file copy (default: 1; >1 reserved).
    #[arg(long = "file-threads", value_name = "N", default_value = "1")]
    pub file_threads: u32,

    /// /SZ — serialize all disk I/O to a single stream (reduces seek thrash).
    #[arg(long = "serialize-io")]
    pub serialize_io: bool,

    // ── Error Handling ───────────────────────────────────────────────────
    /// /R — number of retries per failed file (default: 3).
    #[arg(long = "retries", value_name = "N", default_value = "3")]
    pub retries: u32,

    /// /RI — seconds between retries (default: 5).
    #[arg(long = "retry-interval", value_name = "SECS", default_value = "5")]
    pub retry_interval: u32,

    /// OS error codes that abort the entire job immediately (no retry).
    /// Comma-separated, e.g. --fatal-errors 5,32 for ERROR_ACCESS_DENIED,ERROR_SHARING_VIOLATION.
    #[arg(long = "fatal-errors", value_name = "CODE,...", value_delimiter = ',')]
    pub fatal_errors: Vec<i32>,

    // ── Scheduling ───────────────────────────────────────────────────────
    /// /W — wait until source becomes available before starting.
    #[arg(long = "wait-for-source")]
    pub wait_for_source: bool,

    /// /T /TM — start at or after this time (Unix epoch seconds UTC).
    #[arg(long = "start-at", value_name = "UNIX_SECS")]
    pub start_at: Option<i64>,

    /// /XG — pre-copy command executable; spawned directly, no shell.
    #[arg(long = "pre-command", value_name = "EXE")]
    pub pre_command: Option<String>,

    /// Arguments for the pre-copy command. Repeat for multiple args.
    #[arg(long = "pre-command-arg", value_name = "ARG", requires = "pre_command")]
    pub pre_command_args: Vec<String>,

    /// /XA — post-copy command executable; spawned directly, no shell.
    #[arg(long = "post-command", value_name = "EXE")]
    pub post_command: Option<String>,

    /// Arguments for the post-copy command. Repeat for multiple args.
    #[arg(long = "post-command-arg", value_name = "ARG", requires = "post_command")]
    pub post_command_args: Vec<String>,

    // ── Logging ──────────────────────────────────────────────────────────
    /// /QP — log file path.
    #[arg(long = "log-file", value_name = "PATH")]
    pub log_file: Option<PathBuf>,

    /// /QO — overwrite log file (default: append).
    #[arg(long = "log-overwrite")]
    pub log_overwrite: bool,

    // ── Enhancement (ENH-04) ─────────────────────────────────────────────
    /// Dry run: plan operations but execute nothing.
    #[arg(long = "dry-run", short = 'n')]
    pub dry_run: bool,

    /// Increase log verbosity.
    #[arg(long = "verbose", short = 'v')]
    pub verbose: bool,

    /// Suppress all output except fatal errors (sets log level to warn).
    #[arg(long = "quiet", short = 'q', conflicts_with = "verbose")]
    pub quiet: bool,

    /// Show a live progress bar on stderr during the copy.
    #[arg(long = "progress", conflicts_with = "quiet")]
    pub show_progress: bool,

    // ── Compare Policy ───────────────────────────────────────────────────
    /// /FSS — copy if file size is the same as destination.
    #[arg(long = "copy-if-size-same", conflicts_with = "copy_if_size_diff")]
    pub copy_if_size_same: bool,

    /// /FSD — copy if file size differs from destination.
    #[arg(long = "copy-if-size-diff", conflicts_with = "copy_if_size_same")]
    pub copy_if_size_diff: bool,

    /// /TSS — copy if last-write timestamp is the same as destination.
    #[arg(long = "copy-if-ts-same", conflicts_with_all = ["copy_if_ts_diff", "copy_if_src_newer"])]
    pub copy_if_ts_same: bool,

    /// /TSD — copy if last-write timestamp differs from destination.
    #[arg(long = "copy-if-ts-diff", conflicts_with_all = ["copy_if_ts_same", "copy_if_src_newer"])]
    pub copy_if_ts_diff: bool,

    /// /TSU — copy if source is newer than destination (stricter than default).
    #[arg(long = "copy-if-src-newer", conflicts_with_all = ["copy_if_ts_same", "copy_if_ts_diff"])]
    pub copy_if_src_newer: bool,

    /// /NE — copy only if destination file does not exist (never overwrite).
    #[arg(long = "not-exists", conflicts_with = "exists_only")]
    pub not_exists: bool,

    /// /II — copy only if destination file already exists (no new files).
    #[arg(long = "exists-only", conflicts_with = "not_exists")]
    pub exists_only: bool,

    /// /FAD — copy if file attributes differ from destination.
    #[arg(long = "copy-if-attrs-diff")]
    pub copy_if_attrs_diff: bool,

    // ── File attribute include filters (/IFR /IFH /IFS /IFA /IFC /IFI /IFE /IFT /IFO) ──
    /// /IFR — include only read-only files.
    #[arg(long = "include-readonly")]
    pub include_readonly: bool,

    /// /IFH — include only hidden files.
    #[arg(long = "include-hidden")]
    pub include_hidden: bool,

    /// /IFS — include only system files.
    #[arg(long = "include-system")]
    pub include_system: bool,

    /// /IFA — include only archive files.
    #[arg(long = "include-archive")]
    pub include_archive: bool,

    /// /IFC — include only compressed files.
    #[arg(long = "include-compressed")]
    pub include_compressed: bool,

    /// /IFI — include only non-indexed (not-content-indexed) files.
    #[arg(long = "include-not-indexed")]
    pub include_not_indexed: bool,

    /// /IFE — include only encrypted files.
    #[arg(long = "include-encrypted")]
    pub include_encrypted: bool,

    /// /IFT — include only temporary files.
    #[arg(long = "include-temporary")]
    pub include_temporary: bool,

    /// /IFO — include only offline files.
    #[arg(long = "include-offline")]
    pub include_offline: bool,

    // ── Directory attribute include filters (/IDR /IDH /IDS /IDA) ────────────
    /// /IDR — include only read-only directories.
    #[arg(long = "include-dir-readonly")]
    pub include_dir_readonly: bool,
    /// /IDH — include only hidden directories.
    #[arg(long = "include-dir-hidden")]
    pub include_dir_hidden: bool,
    /// /IDS — include only system directories.
    #[arg(long = "include-dir-system")]
    pub include_dir_system: bool,
    /// /IDA — include only archive directories.
    #[arg(long = "include-dir-archive")]
    pub include_dir_archive: bool,

    // ── File attribute exclude filters (/EFR /EFH /EFS /EFA /EFC /EFI /EFE /EFT /EFO) ──
    /// /EFR — exclude read-only files.
    #[arg(long = "exclude-readonly")]
    pub exclude_readonly: bool,
    /// /EFH — exclude hidden files.
    #[arg(long = "exclude-hidden")]
    pub exclude_hidden: bool,
    /// /EFS — exclude system files.
    #[arg(long = "exclude-system")]
    pub exclude_system: bool,
    /// /EFA — exclude archive files.
    #[arg(long = "exclude-archive")]
    pub exclude_archive: bool,
    /// /EFC — exclude compressed files.
    #[arg(long = "exclude-compressed")]
    pub exclude_compressed: bool,
    /// /EFI — exclude non-indexed files.
    #[arg(long = "exclude-not-indexed")]
    pub exclude_not_indexed: bool,
    /// /EFE — exclude encrypted files.
    #[arg(long = "exclude-encrypted")]
    pub exclude_encrypted: bool,
    /// /EFT — exclude temporary files.
    #[arg(long = "exclude-temporary")]
    pub exclude_temporary: bool,
    /// /EFO — exclude offline files.
    #[arg(long = "exclude-offline")]
    pub exclude_offline: bool,

    // ── Directory attribute exclude filters (/EDR /EDH /EDS /EDA) ────────────
    /// /EDR — exclude read-only directories.
    #[arg(long = "exclude-dir-readonly")]
    pub exclude_dir_readonly: bool,
    /// /EDH — exclude hidden directories.
    #[arg(long = "exclude-dir-hidden")]
    pub exclude_dir_hidden: bool,
    /// /EDS — exclude system directories.
    #[arg(long = "exclude-dir-system")]
    pub exclude_dir_system: bool,
    /// /EDA — exclude archive directories.
    #[arg(long = "exclude-dir-archive")]
    pub exclude_dir_archive: bool,

    // ── Timestamp field flags for compare policy ──────────────────────────
    /// /CCD — use creation date for timestamp comparison.
    #[arg(long = "check-created")]
    pub check_created: bool,

    /// /CLA — use last-access time for timestamp comparison.
    #[arg(long = "check-last-access")]
    pub check_last_access: bool,

    /// /CLW — use last-write time for timestamp comparison (default when any /TS* is set).
    #[arg(long = "check-last-write")]
    pub check_last_write: bool,

    // ── Force-overwrite read-only ─────────────────────────────────────────
    /// /ALWS /O — force overwrite even if destination file is read-only.
    #[arg(long = "force-overwrite")]
    pub force_overwrite: bool,

    // ── Date-range filters ────────────────────────────────────────────────
    /// Include files modified after this Unix timestamp (seconds).
    #[arg(long = "include-after", value_name = "UNIX_SECS")]
    pub include_after: Option<i64>,

    /// Include files modified before this Unix timestamp (seconds).
    #[arg(long = "include-before", value_name = "UNIX_SECS")]
    pub include_before: Option<i64>,

    /// Exclude files modified after this Unix timestamp (seconds).
    #[arg(long = "exclude-after", value_name = "UNIX_SECS")]
    pub exclude_after: Option<i64>,

    /// Exclude files modified before this Unix timestamp (seconds).
    #[arg(long = "exclude-before", value_name = "UNIX_SECS")]
    pub exclude_before: Option<i64>,

    // ── Attribute set/clear after copy (/+R /-R /+H /-H etc.) ────────────
    /// /+R — set read-only attribute on destination after copy.
    #[arg(long = "set-readonly")]
    pub set_readonly: bool,
    /// /-R — clear read-only attribute on destination after copy.
    #[arg(long = "clear-readonly")]
    pub clear_readonly: bool,
    /// /+H — set hidden attribute.
    #[arg(long = "set-hidden")]
    pub set_hidden: bool,
    /// /-H — clear hidden attribute.
    #[arg(long = "clear-hidden")]
    pub clear_hidden: bool,
    /// /+S — set system attribute.
    #[arg(long = "set-system")]
    pub set_system: bool,
    /// /-S — clear system attribute.
    #[arg(long = "clear-system")]
    pub clear_system: bool,
    /// /+A — set archive attribute.
    #[arg(long = "set-archive")]
    pub set_archive: bool,
    /// /-A — clear archive attribute.
    #[arg(long = "clear-archive")]
    pub clear_archive: bool,
    /// /+T — set temporary attribute.
    #[arg(long = "set-temporary")]
    pub set_temporary: bool,
    /// /-T — clear temporary attribute.
    #[arg(long = "clear-temporary")]
    pub clear_temporary: bool,

    // ── Security copy (/CSA with sub-flags) ───────────────────────────────
    /// /CSA — copy security information (requires at least one sub-flag).
    #[arg(long = "copy-security")]
    pub copy_security: bool,
    /// /CSD — copy DACL (requires --copy-security).
    #[arg(long = "copy-security-dacl", requires = "copy_security")]
    pub copy_security_dacl: bool,
    /// /CSG — copy group (requires --copy-security).
    #[arg(long = "copy-security-group", requires = "copy_security")]
    pub copy_security_group: bool,
    /// /CSO — copy owner (requires --copy-security).
    #[arg(long = "copy-security-owner", requires = "copy_security")]
    pub copy_security_owner: bool,
    /// /CSS — copy SACL (requires --copy-security and SeSecurityPrivilege).
    #[arg(long = "copy-security-sacl", requires = "copy_security")]
    pub copy_security_sacl: bool,

    // ── Size compare extension ─────────────────────────────────────────────
    /// /FAS — copy if source file is strictly larger than destination.
    #[arg(long = "copy-if-src-larger", conflicts_with_all = ["copy_if_size_same", "copy_if_size_diff"])]
    pub copy_if_src_larger: bool,

    // ── Security compare (/CSSD / /CDSD) ──────────────────────────────────
    /// /CSSD — skip if security settings are the same on source and destination.
    #[arg(long = "security-same-skip", conflicts_with = "security_diff_copy")]
    pub security_same_skip: bool,

    /// /CDSD — copy if security settings differ between source and destination.
    #[arg(long = "security-diff-copy", conflicts_with = "security_same_skip")]
    pub security_diff_copy: bool,

    // ── Metadata: set fixed timestamp (/L + /SD) ───────────────────────────
    /// /L + /SD — set this Unix timestamp on all destination files instead of
    /// copying the source timestamp. Overrides --copy-timestamps.
    #[arg(long = "set-date", value_name = "UNIX_SECS")]
    pub set_date: Option<i64>,

    // ── Collision policy (consolidate mode) ───────────────────────────────
    /// Collision policy when two sources have the same relative path
    /// (consolidate mode). One of: skip, overwrite, rename, abort.
    /// Default: skip.
    #[arg(long = "collision", value_name = "POLICY", default_value = "skip",
          value_parser = parse_collision_policy)]
    pub collision: CollisionPolicy,

    // ── Logging extras ────────────────────────────────────────────────────
    /// /QN — suppress all log output.
    #[arg(long = "no-log", conflicts_with_all = ["log_overwrite", "log_file"])]
    pub no_log: bool,

    /// /UE — write errors to a separate error log file alongside the main log.
    #[arg(long = "error-log", requires = "log_file")]
    pub error_log: bool,

    // Log field selection flags (F-LOG-07) ─────────────────────────────────
    /// /US — include source path field in log.
    #[arg(long = "log-source-path")]
    pub log_source_path: bool,
    /// /UD — include destination path field in log.
    #[arg(long = "log-dest-path")]
    pub log_dest_path: bool,
    /// /UC — include copied-files list in log.
    #[arg(long = "log-copied")]
    pub log_copied: bool,
    /// /UPF — include purged-file list in log.
    #[arg(long = "log-purged-list")]
    pub log_purged_list: bool,
    /// /UPC — include purged file count in log.
    #[arg(long = "log-purged-count")]
    pub log_purged_count: bool,
    /// /UPS — include purged size in log.
    #[arg(long = "log-purged-size")]
    pub log_purged_size: bool,
    /// /UFC — include copied file count in log.
    #[arg(long = "log-copied-count")]
    pub log_copied_count: bool,
    /// /UCS — include copied size in log.
    #[arg(long = "log-copied-size")]
    pub log_copied_size: bool,
    /// /USC — include source file count in log.
    #[arg(long = "log-src-count")]
    pub log_src_count: bool,
    /// /USS — include source total size in log.
    #[arg(long = "log-src-size")]
    pub log_src_size: bool,
    /// /USD — include source directory count in log.
    #[arg(long = "log-src-dirs")]
    pub log_src_dirs: bool,
    /// /UPR — include average performance in log.
    #[arg(long = "log-perf")]
    pub log_perf: bool,
    /// /UET — include elapsed time in log.
    #[arg(long = "log-elapsed")]
    pub log_elapsed: bool,

    // ── Cancellation cleanup (ENH-07) ─────────────────────────────────────
    /// ENH-07 — what to do with already-copied files when job is cancelled.
    /// One of: leave (default), delete. `delete` removes only files the job
    /// added; a file that replaced an existing one is kept.
    #[arg(long = "cancel-cleanup", value_name = "POLICY", default_value = "leave",
          value_parser = parse_cancel_cleanup)]
    pub cancel_cleanup: CancelCleanup,
}

impl Cli {
    /// Convert parsed CLI args into a validated `JobConfig`.
    pub fn into_job_config(self) -> Result<JobConfig> {
        let mut builder = JobConfigBuilder::new();

        for source in self.sources {
            builder = builder.source(source);
        }

        builder
            .destination(self.destination)
            .purge(PurgePolicy {
                permanent: self.purge_permanently,
                max_percent: self.max_purge_percent,
            })
            .copy_mode(CopyMode {
                purge: self.purge,
                move_files: self.move_files,
                consolidate: self.consolidate,
                verify_after_copy: self.verify,
                dirs_only: self.dirs_only,
                preprocess: self.preprocess,
            })
            .filter(FilterPolicy {
                include_files: self.include_files,
                include_dirs: self.include_dirs,
                exclude_files: self.exclude_files,
                exclude_dirs: self.exclude_dirs,
                include_file_attrs: AttributeFilter {
                    readonly: self.include_readonly,
                    hidden: self.include_hidden,
                    system: self.include_system,
                    archive: self.include_archive,
                    compressed: self.include_compressed,
                    not_indexed: self.include_not_indexed,
                    encrypted: self.include_encrypted,
                    temporary: self.include_temporary,
                    offline: self.include_offline,
                },
                include_dir_attrs: AttributeFilter {
                    readonly: self.include_dir_readonly,
                    hidden:   self.include_dir_hidden,
                    system:   self.include_dir_system,
                    archive:  self.include_dir_archive,
                    ..Default::default()
                },
                exclude_file_attrs: AttributeFilter {
                    readonly:   self.exclude_readonly,
                    hidden:     self.exclude_hidden,
                    system:     self.exclude_system,
                    archive:    self.exclude_archive,
                    compressed: self.exclude_compressed,
                    not_indexed: self.exclude_not_indexed,
                    encrypted:  self.exclude_encrypted,
                    temporary:  self.exclude_temporary,
                    offline:    self.exclude_offline,
                },
                exclude_dir_attrs: AttributeFilter {
                    readonly: self.exclude_dir_readonly,
                    hidden:   self.exclude_dir_hidden,
                    system:   self.exclude_dir_system,
                    archive:  self.exclude_dir_archive,
                    ..Default::default()
                },
                include_after: self.include_after,
                include_before: self.include_before,
                exclude_after: self.exclude_after,
                exclude_before: self.exclude_before,
            })
            .metadata(MetadataPolicy {
                copy_timestamps: self.copy_timestamps,
                copy_attributes: self.copy_attrs,
                copy_security: self.copy_security,
                set_date: self.set_date,
                security_fields: SecurityCopyFields {
                    dacl: self.copy_security_dacl,
                    group: self.copy_security_group,
                    owner: self.copy_security_owner,
                    sacl: self.copy_security_sacl,
                },
                attribute_mutation: AttributeMutation {
                    set: AttributeFilter {
                        readonly:  self.set_readonly,
                        hidden:    self.set_hidden,
                        system:    self.set_system,
                        archive:   self.set_archive,
                        temporary: self.set_temporary,
                        ..Default::default()
                    },
                    clear: AttributeFilter {
                        readonly:  self.clear_readonly,
                        hidden:    self.clear_hidden,
                        system:    self.clear_system,
                        archive:   self.clear_archive,
                        temporary: self.clear_temporary,
                        ..Default::default()
                    },
                },
            })
            .concurrency(ConcurrencyPolicy {
                directory_copy_threads: self.threads,
                file_copy_block_size: self.block_size,
                search_cache_depth: self.queue_depth,
                no_system_cache: self.no_cache,
                process_priority: self.priority,
                search_threads: self.search_threads,
                per_file_copy_threads: self.file_threads,
                serialize_disk_access: self.serialize_io,
            })
            .error(ErrorPolicy {
                retry_count: self.retries,
                retry_interval_secs: self.retry_interval,
                fatal_error_codes: self.fatal_errors,
                ..Default::default()
            })
            .scheduling(SchedulingPolicy {
                wait_for_source: self.wait_for_source,
                start_after: self.start_at,
                pre_copy_command: self.pre_command.map(|exe| HookCommand {
                    executable: exe,
                    args: self.pre_command_args,
                }),
                post_copy_command: self.post_command.map(|exe| HookCommand {
                    executable: exe,
                    args: self.post_command_args,
                }),
            })
            .logging(LoggingPolicy {
                mode: if self.no_log {
                    LogMode::None
                } else if self.log_overwrite {
                    LogMode::Overwrite
                } else {
                    LogMode::Append
                },
                log_file: self.log_file.map(|p| p.to_string_lossy().into_owned()),
                fields: LogFields {
                    source_path:      self.log_source_path,
                    dest_path:        self.log_dest_path,
                    copied_files:     self.log_copied,
                    purged_file_list: self.log_purged_list,
                    purged_count:     self.log_purged_count,
                    purged_size:      self.log_purged_size,
                    copied_count:     self.log_copied_count,
                    copied_size:      self.log_copied_size,
                    source_file_count: self.log_src_count,
                    source_size:      self.log_src_size,
                    source_dir_count: self.log_src_dirs,
                    avg_performance:  self.log_perf,
                    elapsed_time:     self.log_elapsed,
                    error_file:       self.error_log,
                },
            })
            .verify(if self.verify {
                VerifyPolicy::Blake3
            } else {
                VerifyPolicy::None
            })
            .collision(self.collision)
            .cancellation(CancellationPolicy { cleanup: self.cancel_cleanup })
            .compare(ComparePolicy {
                timestamp_tolerance_secs: self.ts_tolerance,
                size: if self.copy_if_size_same {
                    SizePredicate::SkipIfSame
                } else if self.copy_if_size_diff {
                    SizePredicate::SkipIfDifferent
                } else if self.copy_if_src_larger {
                    SizePredicate::SourceLarger
                } else {
                    SizePredicate::AlwaysCopy
                },
                timestamp: if self.copy_if_ts_same {
                    Some(TimestampPredicate::SkipIfSame)
                } else if self.copy_if_ts_diff {
                    Some(TimestampPredicate::SkipIfDifferent)
                } else if self.copy_if_src_newer {
                    Some(TimestampPredicate::SourceNewer)
                } else {
                    None
                },
                timestamp_fields: TimestampFields {
                    creation: self.check_created,
                    last_access: self.check_last_access,
                    last_write: self.check_last_write || (!self.check_created && !self.check_last_access),
                },
                not_exists: self.not_exists,
                exists: self.exists_only,
                attribute_different: self.copy_if_attrs_diff,
                force_overwrite_readonly: self.force_overwrite,
                security_same: self.security_same_skip,
                security_different: self.security_diff_copy,
            })
            .dry_run(self.dry_run)
            .build()
            .map_err(|e| anyhow::anyhow!(e))
            .and_then(|config| {
                // #6.63 — timestamp field validation: /TS* without /CCD|/CLA|/CLW is an error.
                use videscopy_domain::validate_compare_policy;
                let errs = validate_compare_policy(&config.compare);
                if errs.is_empty() {
                    Ok(config)
                } else {
                    Err(anyhow::anyhow!("{}", errs.join("; ")))
                }
            })
    }
}

fn parse_priority(s: &str) -> Result<ProcessPriority, String> {
    match s.to_ascii_lowercase().as_str() {
        "idle"         | "0" => Ok(ProcessPriority::Idle),
        "below-normal" | "1" => Ok(ProcessPriority::BelowNormal),
        "normal"       | "2" => Ok(ProcessPriority::Normal),
        "above-normal" | "3" => Ok(ProcessPriority::AboveNormal),
        "high"         | "4" => Ok(ProcessPriority::High),
        "realtime"     | "5" => Ok(ProcessPriority::Realtime),
        other => Err(format!(
            "unknown priority '{other}': use idle|below-normal|normal|above-normal|high|realtime (or 0–5)"
        )),
    }
}

fn parse_collision_policy(s: &str) -> Result<CollisionPolicy, String> {
    match s.to_ascii_lowercase().as_str() {
        "skip"      => Ok(CollisionPolicy::Skip),
        "overwrite" => Ok(CollisionPolicy::Overwrite),
        "rename"    => Ok(CollisionPolicy::Rename),
        "abort"     => Ok(CollisionPolicy::Abort),
        other       => Err(format!("unknown collision policy '{other}': use skip|overwrite|rename|abort")),
    }
}

fn parse_cancel_cleanup(s: &str) -> Result<CancelCleanup, String> {
    match s.to_ascii_lowercase().as_str() {
        "leave"  => Ok(CancelCleanup::Leave),
        "delete" => Ok(CancelCleanup::Delete),
        other    => Err(format!("unknown cancel-cleanup policy '{other}': use leave|delete")),
    }
}
