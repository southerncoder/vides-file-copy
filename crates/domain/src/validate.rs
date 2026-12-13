//! What a job asks for that this build cannot do.

use crate::config::JobConfig;
use crate::policy::{AttributeFilter, ConcurrencyPolicy, LogFields};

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
    if !cfg!(windows) && uses_attributes(config) {
        return Err("file attributes are only supported on Windows".into());
    }
    let concurrency = &config.concurrency;

    let default = ConcurrencyPolicy::default();
    let mut ignored = Vec::new();
    if concurrency.no_system_cache && !cfg!(windows) {
        ignored.push("bypass system cache");
    }
    if concurrency.search_threads != default.search_threads {
        ignored.push("search threads");
    }
    if concurrency.per_file_copy_threads != default.per_file_copy_threads {
        ignored.push("per-file copy threads");
    }
    if cfg!(windows) && concurrency.file_copy_block_size != default.file_copy_block_size {
        ignored.push("block size");
    }
    if config.logging.fields != LogFields::default() {
        ignored.push("log field selection (every file is logged)");
    }
    Ok(ignored.iter().map(|name| format!("ignored setting: {name}")).collect())
}

/// Whether the job picks, compares or changes files by their attributes.
fn uses_attributes(config: &JobConfig) -> bool {
    let filter = &config.filter;
    let mutation = &config.metadata.attribute_mutation;
    config.compare.attribute_different
        || [
            &filter.include_file_attrs,
            &filter.include_dir_attrs,
            &filter.exclude_file_attrs,
            &filter.exclude_dir_attrs,
            &mutation.set,
            &mutation.clear,
        ]
        .into_iter()
        .any(|attributes| *attributes != AttributeFilter::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{ProcessPriority, TimestampPredicate};
    use std::path::PathBuf;

    fn job() -> JobConfig {
        let mut builder = crate::config::JobConfigBuilder::new();
        builder = builder.source(PathBuf::from("a")).destination(PathBuf::from("b"));
        builder.build().unwrap()
    }

    #[cfg(not(windows))]
    #[test]
    fn settings_that_change_which_files_are_touched_are_refused() {
        let mut exclude_hidden = job();
        exclude_hidden.filter.exclude_file_attrs.hidden = true;
        let mut include_dirs = job();
        include_dirs.filter.include_dir_attrs.readonly = true;
        let mut set_readonly = job();
        set_readonly.metadata.attribute_mutation.set.readonly = true;
        let mut clear_archive = job();
        clear_archive.metadata.attribute_mutation.clear.archive = true;
        let mut attributes_differ = job();
        attributes_differ.compare.attribute_different = true;

        for config in [exclude_hidden, include_dirs, set_readonly, clear_archive, attributes_differ] {
            let refusal = validate(&config).unwrap_err();
            assert!(refusal.contains("attribute"), "{refusal}");
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn bypassing_the_system_cache_is_ignored_off_windows() {
        let mut config = job();
        config.concurrency.no_system_cache = true;
        assert_eq!(validate(&config), Ok(vec!["ignored setting: bypass system cache".into()]));
    }

    #[test]
    fn serialized_disk_access_is_applied() {
        let mut config = job();
        config.concurrency.serialize_disk_access = true;
        assert_eq!(validate(&config), Ok(vec![]));
    }

    #[test]
    fn process_priority_is_applied() {
        let mut config = job();
        config.concurrency.process_priority = ProcessPriority::BelowNormal;
        assert_eq!(validate(&config), Ok(vec![]));
    }

    #[test]
    fn creation_and_last_access_comparison_is_applied() {
        let mut config = job();
        config.compare.timestamp = Some(TimestampPredicate::SkipIfDifferent);
        config.compare.timestamp_fields.creation = true;
        config.compare.timestamp_fields.last_access = true;
        assert_eq!(validate(&config), Ok(vec![]));
    }

    #[test]
    fn queue_depth_is_applied() {
        let mut config = job();
        config.concurrency.search_cache_depth = 9;
        assert_eq!(validate(&config), Ok(vec![]));
    }
}
