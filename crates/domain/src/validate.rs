//! What a job asks for that this build cannot do.

use crate::config::JobConfig;
use crate::policy::{ConcurrencyPolicy, LogFields, ProcessPriority};

/// `Err` refuses the job; `Ok` lists settings that will be ignored.
pub fn validate(config: &JobConfig) -> Result<Vec<String>, String> {
    let compare = &config.compare;
    if compare.security_same || compare.security_different {
        return Err("comparing security settings is not supported".into());
    }
    if config.network.ftp_account.is_some() {
        return Err("FTP is not supported".into());
    }
    let metadata = &config.metadata;
    if metadata.copy_security {
        if !cfg!(windows) {
            return Err("copying security settings is only supported on Windows".into());
        }
        let f = &metadata.security_fields;
        if !(f.dacl || f.group || f.owner || f.sacl) {
            return Err("copy security needs at least one of DACL, group, owner or SACL".into());
        }
    }
    let concurrency = &config.concurrency;
    if concurrency.no_system_cache && !cfg!(windows) {
        return Err("bypassing the system cache is only supported on Windows".into());
    }

    let default = ConcurrencyPolicy::default();
    let mut ignored = Vec::new();
    if concurrency.search_threads != default.search_threads {
        ignored.push("search threads");
    }
    if concurrency.per_file_copy_threads != default.per_file_copy_threads {
        ignored.push("per-file copy threads");
    }
    if concurrency.serialize_disk_access {
        ignored.push("serialize disk access");
    }
    if concurrency.process_priority != ProcessPriority::Normal {
        ignored.push("process priority");
    }
    if cfg!(windows) && concurrency.file_copy_block_size != default.file_copy_block_size {
        ignored.push("block size");
    }
    if compare.timestamp.is_some()
        && (compare.timestamp_fields.creation || compare.timestamp_fields.last_access)
    {
        ignored.push("created/last-access comparison (last write is compared)");
    }
    if config.logging.fields != LogFields::default() {
        ignored.push("log field selection (every file is logged)");
    }
    Ok(ignored.iter().map(|name| format!("ignored setting: {name}")).collect())
}
