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
    if !cfg!(windows) && uses_windows_only_attributes(config) {
        return Err("only the read-only and hidden file attributes are supported outside \
                    Windows, and hidden cannot be set or cleared"
            .into());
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
    let logging = &config.logging;
    if logging.log_file.is_none() && logging.fields != LogFields::default() {
        ignored.push("log field selection (there is no log file)");
    }
    Ok(ignored.iter().map(|name| format!("ignored setting: {name}")).collect())
}

/// Whether the job needs an attribute that only Windows has. Elsewhere files can
/// be picked and compared by read-only and hidden, and only read-only changed.
fn uses_windows_only_attributes(config: &JobConfig) -> bool {
    let filter = &config.filter;
    let mutation = &config.metadata.attribute_mutation;
    let none = AttributeFilter::default();

    let picks = [
        &filter.include_file_attrs,
        &filter.include_dir_attrs,
        &filter.exclude_file_attrs,
        &filter.exclude_dir_attrs,
    ]
    .into_iter()
    .any(|picked| AttributeFilter { readonly: false, hidden: false, ..picked.clone() } != none);

    let changes = [&mutation.set, &mutation.clear]
        .into_iter()
        .any(|changed| AttributeFilter { readonly: false, ..changed.clone() } != none);

    picks || changes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_fields_without_a_log_file_are_listed_as_ignored() {
        let mut config = crate::config::JobConfigBuilder::new()
            .source("src")
            .destination("dst")
            .build()
            .unwrap();
        config.logging.fields.copied_files = true;
        assert_eq!(
            validate(&config).unwrap(),
            ["ignored setting: log field selection (there is no log file)"]
        );
    }
    use crate::policy::{ProcessPriority, TimestampPredicate};
    use std::path::PathBuf;

    fn job() -> JobConfig {
        let mut builder = crate::config::JobConfigBuilder::new();
        builder = builder.source(PathBuf::from("a")).destination(PathBuf::from("b"));
        builder.build().unwrap()
    }

    #[cfg(not(windows))]
    #[test]
    fn attributes_that_only_windows_has_are_refused() {
        let mut exclude_system = job();
        exclude_system.filter.exclude_file_attrs.system = true;
        let mut include_dirs = job();
        include_dirs.filter.include_dir_attrs.archive = true;
        let mut with_hidden = job();
        with_hidden.filter.include_file_attrs.hidden = true;
        with_hidden.filter.include_file_attrs.compressed = true;
        let mut set_hidden = job();
        set_hidden.metadata.attribute_mutation.set.hidden = true;
        let mut clear_hidden = job();
        clear_hidden.metadata.attribute_mutation.clear.hidden = true;
        let mut clear_archive = job();
        clear_archive.metadata.attribute_mutation.clear.archive = true;

        for config in
            [exclude_system, include_dirs, with_hidden, set_hidden, clear_hidden, clear_archive]
        {
            let refusal = validate(&config).unwrap_err();
            assert!(refusal.contains("attribute"), "{refusal}");
        }
    }

    #[test]
    fn read_only_and_hidden_are_applied() {
        let mut config = job();
        for filter in [
            &mut config.filter.include_file_attrs,
            &mut config.filter.include_dir_attrs,
            &mut config.filter.exclude_file_attrs,
            &mut config.filter.exclude_dir_attrs,
        ] {
            filter.readonly = true;
            filter.hidden = true;
        }
        config.metadata.attribute_mutation.set.readonly = true;
        config.metadata.attribute_mutation.clear.readonly = true;
        config.compare.attribute_different = true;
        assert_eq!(validate(&config), Ok(vec![]));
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
