//! The job's log file: one NDJSON line per file, then a summary.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result};
use tracing::warn;
use videscopy_domain::config::JobConfig;
use videscopy_domain::policy::LogMode;
use videscopy_verify_log::log::{FileLogSink, LogRecord, LogSink};

pub(crate) struct JobLog {
    pub path: PathBuf,
    sink: Mutex<FileLogSink>,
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
        Ok(Some(Self { path, sink: Mutex::new(sink) }))
    }

    pub(crate) fn file(&self, event: &'static str, source: &Path, destination: Option<&Path>, bytes: u64) {
        let level = if event == "failed" { "ERROR" } else { "INFO" };
        let mut record = LogRecord::new(level, event)
            .source(source.display().to_string())
            .bytes(bytes);
        if let Some(destination) = destination {
            record = record.destination(destination.display().to_string());
        }
        self.write(record);
    }

    pub(crate) fn summary(&self, detail: String) {
        self.write(LogRecord::new("INFO", "summary").detail(detail));
    }

    fn write(&self, record: LogRecord) {
        let mut sink = self.sink.lock().unwrap();
        if let Err(e) = sink.write(&record).and_then(|()| sink.flush()) {
            warn!(path = %self.path.display(), error = %e, "log write failed");
        }
    }
}
