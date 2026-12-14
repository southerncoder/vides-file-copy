//! The job's log file: one NDJSON line per file, then a summary. When log
//! fields are selected, the log holds only those; selecting only paths keeps every
//! record.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tracing::warn;
use videscopy_domain::config::JobConfig;
use videscopy_domain::policy::{LogFields, LogMode};
use videscopy_verify_log::log::{FileLogSink, LogRecord, LogSink};

pub(crate) struct JobLog {
    pub path: PathBuf,
    sink: Mutex<FileLogSink>,
    fields: LogFields,
    /// Something other than a path was selected, so only that is logged.
    narrowed: bool,
    opened: Instant,
    /// How long it took to copy, for the speed: verify and purge come after.
    copied_in: OnceLock<Duration>,
}

/// The counts a summary can report.
#[derive(Default)]
pub(crate) struct Totals {
    pub copied: u64,
    pub skipped: u64,
    pub failed: u64,
    pub purged: u64,
    pub bytes: u64,
    pub purged_bytes: u64,
    pub source_files: u64,
    pub source_bytes: u64,
    pub source_dirs: u64,
}

impl JobLog {
    /// `None` when the job keeps no log. A dry run writes nothing.
    pub(crate) fn open(config: &JobConfig) -> Result<Option<Self>> {
        let logging = &config.logging;
        let Some(file) = &logging.log_file else { return Ok(None) };
        if logging.mode == LogMode::None || config.dry_run {
            return Ok(None);
        }
        let path = PathBuf::from(file);
        let sink = FileLogSink::open(&path, logging.mode == LogMode::Append)
            .with_context(|| format!("cannot open log file {file}"))?;
        let fields = logging.fields.clone();
        let paths_cleared = LogFields { source_path: false, dest_path: false, ..fields.clone() };
        let narrowed = paths_cleared != LogFields::default();
        Ok(Some(Self { path, sink: Mutex::new(sink), fields, narrowed, opened: Instant::now(), copied_in: OnceLock::new() }))
    }

    pub(crate) fn file(&self, event: &'static str, source: &Path, destination: Option<&Path>, bytes: u64) {
        let fields = &self.fields;
        if self.narrowed {
            let wanted = match event {
                "copied" => fields.copied_files,
                "purged" => fields.purged_file_list,
                "failed" => fields.error_file,
                _ => false,
            };
            if !wanted {
                return;
            }
        }
        // With neither path selected, a narrowed log names the source.
        let (with_source, with_destination) = match (fields.source_path, fields.dest_path) {
            (false, false) => (true, !self.narrowed),
            // A record with no destination keeps its only path.
            (source, dest) => (source || destination.is_none(), dest),
        };
        let level = if event == "failed" { "ERROR" } else { "INFO" };
        let mut record = LogRecord::new(level, event).bytes(bytes);
        if with_source {
            record = record.source(source.display().to_string());
        }
        if with_destination && let Some(destination) = destination {
            record = record.destination(destination.display().to_string());
        }
        self.write(record);
    }

    /// A failure other than a copy's. Only an error log records these, so the
    /// log with no selection stays as it was.
    pub(crate) fn other_failure(&self, source: &Path, destination: Option<&Path>) {
        if self.fields.error_file {
            self.file("failed", source, destination, 0);
        }
    }

    pub(crate) fn copying_finished(&self) {
        let _ = self.copied_in.set(self.opened.elapsed());
    }

    pub(crate) fn summary(&self, totals: &Totals) {
        let record = LogRecord::new("INFO", "summary");
        let fields = &self.fields;
        if !self.narrowed {
            self.write(record.detail(format!(
                "copied={} skipped={} failed={} purged={} bytes={}",
                totals.copied, totals.skipped, totals.failed, totals.purged, totals.bytes,
            )));
            return;
        };

        let elapsed = self.opened.elapsed();
        let per_second = (totals.bytes as f64 / self.copied_in.get().copied().unwrap_or(elapsed).as_secs_f64().max(0.001)) as u64;
        let detail = [
            (fields.source_file_count, "source_files", totals.source_files),
            (fields.source_size, "source_bytes", totals.source_bytes),
            (fields.source_dir_count, "source_dirs", totals.source_dirs),
            (fields.copied_count, "copied", totals.copied),
            (fields.copied_size, "bytes", totals.bytes),
            (fields.purged_count, "purged", totals.purged),
            (fields.purged_size, "purged_bytes", totals.purged_bytes),
            (fields.avg_performance, "bytes_per_sec", per_second),
        ]
        .into_iter()
        .filter(|(selected, ..)| *selected)
        .map(|(_, name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join(" ");

        if detail.is_empty() && !fields.elapsed_time {
            return;
        }
        let mut record = record;
        if !detail.is_empty() {
            record = record.detail(detail);
        }
        if fields.elapsed_time {
            record = record.elapsed_ms(elapsed.as_millis() as u64);
        }
        self.write(record);
    }

    fn write(&self, record: LogRecord) {
        let mut sink = self.sink.lock().unwrap();
        if let Err(e) = sink.write(&record).and_then(|()| sink.flush()) {
            warn!(path = %self.path.display(), error = %e, "log write failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use videscopy_domain::config::JobConfigBuilder;

    #[test]
    fn copy_speed_leaves_out_what_follows_the_copying() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("job.log");
        let mut config = JobConfigBuilder::new().source("s").destination("d").build().unwrap();
        config.logging.log_file = Some(path.to_string_lossy().into_owned());
        config.logging.fields.avg_performance = true;
        let log = JobLog::open(&config).unwrap().unwrap();

        std::thread::sleep(std::time::Duration::from_millis(100));
        log.copying_finished();
        // Verify and purge happen here.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        log.summary(&Totals { bytes: 1_000_000, ..Default::default() });

        let text = std::fs::read_to_string(path).unwrap();
        let speed: u64 = text
            .split("bytes_per_sec=")
            .nth(1)
            .unwrap()
            .split(|c: char| !c.is_ascii_digit())
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert!(speed > 2_000_000, "{speed}");
    }
}
