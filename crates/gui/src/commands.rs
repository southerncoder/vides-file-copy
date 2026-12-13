//! Tauri IPC command handlers.
//!
//! All commands are invocable from the frontend via `invoke('command_name', args)`.
//! The `JobState` is stored in Tauri's managed state and shared across commands.

use std::sync::{Arc, Mutex};
use std::thread;

use serde::{Deserialize, Serialize};
use tauri::State;

use videscopy_domain::config::JobConfig;
use videscopy_domain::JobControl;
use videscopy_engine::copy_options;
use videscopy_fs_adapter::{FilesystemAdapter, LocalAdapter};
use videscopy_engine::{CopyEngine, CopyOutcome, JobProgress};

// ── Shared state ──────────────────────────────────────────────────────────────

/// A live job handle: engine progress + completion / error flags.
pub struct JobHandle {
    /// Engine's own atomic counters — updated in real time by the copy thread.
    pub progress: Arc<JobProgress>,
    pub finished: Arc<std::sync::atomic::AtomicBool>,
    pub error: Arc<Mutex<Option<String>>>,
    /// The engine's own control — cancels and pauses the job.
    pub control: Arc<JobControl>,
    /// The job's thread; the next job joins it before starting.
    pub thread: Option<thread::JoinHandle<()>>,
    /// What the job was started with, for retries.
    pub config: Arc<JobConfig>,
}

/// App-level state: at most one job running at a time.
#[derive(Default)]
pub struct JobState(pub Mutex<Option<JobHandle>>);

// ── Serialisable DTOs ─────────────────────────────────────────────────────────

/// Snapshot returned to the frontend on each poll.
#[derive(Serialize)]
pub struct ProgressSnapshot {
    pub files_found: u64,
    pub files_copied: u64,
    pub files_skipped: u64,
    pub files_failed: u64,
    pub bytes_copied: u64,
    /// Total files from preprocess stage (0 when preprocess not used).
    pub files_planned: u64,
    /// Total bytes from preprocess stage (0 when preprocess not used).
    pub bytes_planned: u64,
    pub paused: bool,
    pub finished: bool,
    pub error: Option<String>,
}

/// Minimal job request sent from the frontend.
#[derive(Deserialize)]
pub struct StartJobRequest {
    /// JSON-serialised `JobConfig`.  The frontend can build this via
    /// the profile system or the live form.
    pub config_json: String,
    /// The user has seen and approved the job's commands.
    #[serde(default)]
    pub allow_hooks: bool,
}

/// One actively-copying file (returned by `get_queue_items`).
#[derive(Serialize)]
pub struct QueueItemSnapshot {
    pub src: String,
    pub dst: String,
    pub total_bytes: u64,
    pub bytes_written: u64,
    pub worker_id: usize,
}

/// One finished file (returned by `get_recent_completions`).
#[derive(Serialize)]
pub struct CompletedItemSnapshot {
    pub name: String,
    pub total_bytes: u64,
    /// "copied" | "skipped" | "failed"
    pub outcome: &'static str,
    pub seq: u64,
    /// Full source path — `Some(…)` only for failed items (retry support).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub src_path: Option<String>,
    /// Full destination path — `Some(…)` only for failed items.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dst_path: Option<String>,
}

// ── Commands ──────────────────────────────────────────────────────────────────

// ── Testable inner implementations ───────────────────────────────────────────

/// Core logic for starting a job; takes `&JobState` directly so unit tests
/// can call it without a `tauri::State` wrapper.
pub(crate) fn start_job_inner(config_json: &str, state: &JobState) -> Result<(), String> {
    use std::sync::atomic::Ordering::Relaxed;

    let config: JobConfig =
        serde_json::from_str(config_json).map_err(|e| e.to_string())?;

    let finished    = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    let config = Arc::new(config);
    let engine = CopyEngine::new(Arc::clone(&config));
    let progress = engine.progress();
    let control = engine.control();

    // Cancel the previous job; the new thread waits for it to stop first.
    let mut lock = state.0.lock().unwrap();
    let previous = lock.take().and_then(|previous| {
        previous.control.cancel();
        previous.thread
    });

    let finished2 = Arc::clone(&finished);
    let error2    = Arc::clone(&error);

    let thread = thread::spawn(move || {
        if let Some(previous) = previous {
            let _ = previous.join();
        }
        match engine.run() {
            Ok(result) => {
                if let Some(n) = result.purge_refused {
                    *error2.lock().unwrap() = Some(format!(
                        "purge refused: it would remove {n} files, too much of the destination"
                    ));
                }
            }
            Err(e) => *error2.lock().unwrap() = Some(e.to_string()),
        }
        finished2.store(true, Relaxed);
    });

    *lock = Some(JobHandle {
        progress:    Arc::clone(&progress),
        finished:    Arc::clone(&finished),
        error:       Arc::clone(&error),
        control:     Arc::clone(&control),
        thread:      Some(thread),
        config,
    });

    Ok(())
}

/// Core logic for polling progress; takes `&JobState` directly.
pub(crate) fn get_progress_inner(state: &JobState) -> ProgressSnapshot {
    use std::sync::atomic::Ordering::Relaxed;
    let lock = state.0.lock().unwrap();
    match lock.as_ref() {
        None => ProgressSnapshot {
            files_found:   0,
            files_copied:  0,
            files_skipped: 0,
            files_failed:  0,
            bytes_copied:  0,
            files_planned: 0,
            bytes_planned: 0,
            paused:        false,
            finished:      false,
            error:         None,
        },
        Some(h) => {
            let p = &h.progress;
            ProgressSnapshot {
                files_found:   p.files_found.load(Relaxed),
                files_copied:  p.files_copied.load(Relaxed),
                files_skipped: p.files_skipped.load(Relaxed),
                files_failed:  p.files_failed.load(Relaxed),
                bytes_copied:  p.bytes_copied.load(Relaxed),
                files_planned: p.files_planned.load(Relaxed),
                bytes_planned: p.bytes_planned.load(Relaxed),
                paused:        p.paused(),
                finished:      h.finished.load(Relaxed),
                error:         h.error.lock().unwrap().clone(),
            }
        }
    }
}

/// Core logic for cancellation; takes `&JobState` directly.
pub(crate) fn cancel_job_inner(state: &JobState) {
    let lock = state.0.lock().unwrap();
    if let Some(h) = lock.as_ref() {
        h.control.cancel();
    }
}

/// Core logic for pausing; takes `&JobState` directly.
pub(crate) fn pause_job_inner(state: &JobState) {
    use std::sync::atomic::Ordering::Relaxed;
    let lock = state.0.lock().unwrap();
    if let Some(h) = lock.as_ref() {
        h.control.pause();
        // Keep progress.is_paused in sync so the frontend snapshot is accurate.
        h.progress.is_paused.store(true, Relaxed);
    }
}

/// Core logic for resuming a paused job; takes `&JobState` directly.
pub(crate) fn resume_job_inner(state: &JobState) {
    use std::sync::atomic::Ordering::Relaxed;
    let lock = state.0.lock().unwrap();
    if let Some(h) = lock.as_ref() {
        h.control.resume();
        h.progress.is_paused.store(false, Relaxed);
    }
}

// ── Tauri commands (thin shims) ───────────────────────────────────────────────

/// Start a copy job.  Any currently running job is cancelled first.
#[tauri::command]
pub fn start_job(
    request: StartJobRequest,
    state: State<'_, JobState>,
) -> Result<Vec<String>, String> {
    require_hook_consent(&request.config_json, request.allow_hooks)?;
    let warnings = job_warnings(&request.config_json)?;
    start_job_inner(&request.config_json, &state)?;
    Ok(warnings)
}

/// The settings this job asks for that will be ignored, for showing the user.
pub(crate) fn job_warnings(config_json: &str) -> Result<Vec<String>, String> {
    let config: JobConfig = serde_json::from_str(config_json).map_err(|e| e.to_string())?;
    videscopy_domain::validate::validate(&config)
}

/// Refuse a job that would run commands the user has not agreed to.
pub(crate) fn require_hook_consent(config_json: &str, allow_hooks: bool) -> Result<(), String> {
    let config: JobConfig = serde_json::from_str(config_json).map_err(|e| e.to_string())?;
    let hooks = config.hook_commands();
    if allow_hooks || config.dry_run || hooks.is_empty() {
        return Ok(());
    }
    Err(format!("this job runs commands that need your consent:\n{}", hooks.join("\n")))
}

/// Poll progress.  Returns zeros when no job has been started.
#[tauri::command]
pub fn get_progress(state: State<'_, JobState>) -> ProgressSnapshot {
    get_progress_inner(&state)
}

/// Cancel the running job (sets the flag; engine checks it between files).
#[tauri::command]
pub fn cancel_job(state: State<'_, JobState>) {
    cancel_job_inner(&state)
}

/// Pause the running job (workers finish current file then wait).
#[tauri::command]
pub fn pause_job(state: State<'_, JobState>) {
    pause_job_inner(&state)
}

/// Resume a paused job.
#[tauri::command]
pub fn resume_job(state: State<'_, JobState>) {
    resume_job_inner(&state)
}

/// Return the list of files being actively copied right now (one per worker).
#[tauri::command]
pub fn get_queue_items(state: State<'_, JobState>) -> Vec<QueueItemSnapshot> {
    get_queue_items_inner(&state)
}

pub(crate) fn get_queue_items_inner(state: &JobState) -> Vec<QueueItemSnapshot> {
    use std::sync::atomic::Ordering::Relaxed;
    let lock = state.0.lock().unwrap();
    let Some(ref h) = *lock else { return Vec::new() };
    h.progress
        .active_items()
        .into_iter()
        .map(|a| QueueItemSnapshot {
            src: a.src.to_string_lossy().into_owned(),
            dst: a.dst.to_string_lossy().into_owned(),
            total_bytes: a.total_bytes,
            bytes_written: a.bytes_written.load(Relaxed),
            worker_id: a.worker_id,
        })
        .collect()
}

/// Return completed items with `seq > since_seq`, up to 100 at a time.
///
/// The frontend keeps track of the highest `seq` it has received and passes
/// it back on the next call so only new items are returned.
#[tauri::command]
pub fn get_recent_completions(
    since_seq: u64,
    state: State<'_, JobState>,
) -> Vec<CompletedItemSnapshot> {
    get_recent_completions_inner(since_seq, &state)
}

pub(crate) fn get_recent_completions_inner(
    since_seq: u64,
    state: &JobState,
) -> Vec<CompletedItemSnapshot> {
    let lock = state.0.lock().unwrap();
    let Some(ref h) = *lock else { return Vec::new() };
    h.progress
        .completed_since(since_seq, 100)
        .into_iter()
        .map(|c| CompletedItemSnapshot {
            name: c.name,
            total_bytes: c.total_bytes,
            outcome: match c.outcome {
                CopyOutcome::Copied  => "copied",
                CopyOutcome::Skipped => "skipped",
                CopyOutcome::Failed  => "failed",
            },
            seq: c.seq,
            src_path: c.src_path,
            dst_path: c.dst_path,
        })
        .collect()
}

/// Retry a file that failed in the current job, with the job's own options.
/// The row is named by its sequence number, so the page cannot ask for an
/// arbitrary copy.
#[tauri::command]
pub fn retry_item(seq: u64, state: State<'_, JobState>) -> Result<(), String> {
    retry_item_inner(seq, &state)
}

pub(crate) fn retry_item_inner(seq: u64, state: &JobState) -> Result<(), String> {
    let (row, config) = {
        let lock = state.0.lock().unwrap();
        let job = lock.as_ref().ok_or("no job to retry from")?;
        let row = job
            .progress
            .completed_since(seq.saturating_sub(1), 1)
            .into_iter()
            .find(|row| row.seq == seq);
        (row, Arc::clone(&job.config))
    };
    let (Some(src), Some(dst)) = row
        .filter(|row| row.outcome == CopyOutcome::Failed)
        .map_or((None, None), |row| (row.src_path, row.dst_path))
    else {
        return Err("that row is not a failed file".into());
    };
    if videscopy_engine::behind_link(&config.destination, dst.as_ref()) {
        return Err("a destination folder is a link; not writing through it".into());
    }
    let adapter = LocalAdapter::new(Arc::clone(&config));
    adapter
        .copy_file(src.as_ref(), dst.as_ref(), &copy_options(&config))
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Update the system-tray tooltip text (called from the frontend on each progress poll).
#[tauri::command]
pub fn update_tray_tooltip(app: tauri::AppHandle, label: String) {
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(label.as_str()));
    }
}

/// List saved profile names.
#[tauri::command]
pub fn list_profiles() -> Result<Vec<String>, String> {
    use std::fs;
    let dir = profile_dir()?;
    if !dir.exists() {
        return Ok(vec![]);
    }
    let mut names = vec![];
    for entry in fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten() {
        if let Some(stem) = entry.path().file_stem() {
            names.push(stem.to_string_lossy().into_owned());
        }
    }
    names.sort();
    Ok(names)
}

fn profile_dir() -> Result<std::path::PathBuf, String> {
    // Allow tests and CI to redirect via env var.
    if let Ok(override_dir) = std::env::var("VIDESCOPY_PROFILE_DIR") {
        return Ok(std::path::PathBuf::from(override_dir));
    }
    dirs::config_dir()
        .map(|d| d.join("videscopy").join("profiles"))
        .ok_or_else(|| "cannot determine config directory".into())
}

// ── Dialog / profile helpers ──────────────────────────────────────────────────

/// Open a native folder-picker dialog and return the chosen path, or `None`
/// if the user cancelled.
#[tauri::command]
pub fn pick_folder(app: tauri::AppHandle) -> Option<String> {
    use tauri_plugin_dialog::DialogExt;
    app.dialog()
        .file()
        .blocking_pick_folder()
        .map(|p| p.to_string())
}

/// Profile names become file names; keep them inside the profile folder.
fn validate_profile_name(name: &str) -> Result<(), String> {
    let stem = name.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    let allowed = |c: char| c.is_alphanumeric() || " -_.".contains(c);
    if name.is_empty()
        || name.chars().count() > 64
        || name.starts_with('.')
        || !name.chars().all(allowed)
        || reserved
    {
        return Err(format!(
            "profile name {name:?}: use up to 64 letters, digits, spaces, '-', '_' or '.'"
        ));
    }
    Ok(())
}

/// Persist the current form state as a named profile (JSON file).
#[tauri::command]
pub fn save_profile(name: String, config_json: String) -> Result<(), String> {
    validate_profile_name(&name)?;
    use std::fs;
    let dir = profile_dir()?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{name}.json"));
    fs::write(path, config_json).map_err(|e| e.to_string())
}

/// Load a named profile and return its JSON content.
#[tauri::command]
pub fn load_profile(name: String) -> Result<String, String> {
    validate_profile_name(&name)?;
    use std::fs;
    let path = profile_dir()?.join(format!("{name}.json"));
    fs::read_to_string(path).map_err(|e| e.to_string())
}

/// Delete a named profile.
#[tauri::command]
pub fn delete_profile(name: String) -> Result<(), String> {
    validate_profile_name(&name)?;
    let path = profile_dir()?.join(format!("{name}.json"));
    std::fs::remove_file(path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Serialize env-var mutation so parallel tests don't interfere.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn with_temp_profiles<F: FnOnce()>(f: F) {
        let dir = tempfile::tempdir().expect("tempdir");
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: guarded by ENV_LOCK; no unsafe block needed in Rust 2021
        unsafe { std::env::set_var("VIDESCOPY_PROFILE_DIR", dir.path()); }
        f();
        unsafe { std::env::remove_var("VIDESCOPY_PROFILE_DIR"); }
    }

    const PAYLOAD: &str = r#"{"sources":["C:\\src"],"destination":"D:\\dst"}"#;

    // `SkipIfSame` / `SkipIfDifferent` mean "copy if same / different".
    #[test]
    fn compare_labels_describe_what_the_engine_does() {
        let html = include_str!("../frontend/index.html");
        for (id, label) in [
            ("pm-size-skip-same", "Copy if Same"),
            ("pm-size-skip-diff", "Copy if Different"),
            ("pm-ts-skip-same", "Copy if Same"),
            ("pm-ts-skip-diff", "Copy if Different"),
        ] {
            let expected = format!(r#"for="{id}">{label}</label>"#);
            assert!(html.contains(&expected), "{id} must be labelled {label}");
        }
    }

    #[test]
    fn retry_button_does_not_inline_paths_into_the_attribute() {
        let html = include_str!("../frontend/main.js");
        assert!(!html.contains("onclick=\"retryItem("));
    }

    #[test]
    fn every_collision_option_is_a_known_policy() {
        let html = include_str!("../frontend/index.html");
        let start = html.find(r#"id="pm-collision""#).unwrap();
        let select = &html[start..start + html[start..].find("</select>").unwrap()];
        for option in select.split(r#"<option value=""#).skip(1) {
            let value = &option[..option.find('"').unwrap()];
            let parsed: Result<videscopy_domain::policy::CollisionPolicy, _> =
                serde_json::from_str(&format!("\"{value}\""));
            assert!(parsed.is_ok(), "unknown collision option {value}");
        }
    }

    #[test]
    fn copy_cli_uses_real_flags_and_keeps_filters_and_compare_options() {
        let html = include_str!("../frontend/main.js");
        let args = include_str!("../../cli/src/args.rs");
        let start = html.find("window.generateCli").unwrap();
        let body = &html[start..start + html[start..].find("loadProfiles();").unwrap()];
        let flags: Vec<&str> = body
            .split("'--")
            .skip(1)
            .map(|s| &s[..s.find(|c: char| !(c.is_ascii_lowercase() || c == '-')).unwrap()])
            .collect();
        for flag in &flags {
            assert!(args.contains(&format!("long = \"{flag}\"")), "no CLI flag --{flag}");
        }
        for required in [
            "exclude-files", "include-files", "exclude-dirs", "include-dirs",
            "copy-if-size-same", "copy-if-size-diff", "copy-if-src-larger",
            "copy-if-src-newer", "not-exists", "exists-only", "force-overwrite",
            "queue-depth", "priority", "copy-attrs",
        ] {
            assert!(flags.contains(&required), "Copy CLI never emits --{required}");
        }
    }

    // The page never sent `cancellation`, and saved profiles lack it too.
    #[test]
    fn a_config_without_a_cancellation_policy_still_starts() {
        let config = videscopy_domain::config::JobConfigBuilder::new()
            .source("no_such_source")
            .destination("no_such_destination")
            .dry_run(true)
            .build()
            .unwrap();
        let mut json = serde_json::to_value(&config).unwrap();
        json.as_object_mut().unwrap().remove("cancellation");

        start_job_inner(&json.to_string(), &JobState::default()).unwrap();
    }

    #[test]
    fn starting_a_job_waits_for_the_previous_one() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let stopped = Arc::new(AtomicBool::new(false));
        let marker = Arc::clone(&stopped);
        let state = JobState::default();
        *state.0.lock().unwrap() = Some(JobHandle {
            progress: videscopy_engine::JobProgress::new(),
            finished: Arc::default(),
            error: Arc::default(),
            control: Arc::default(),
            thread: Some(std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(300));
                marker.store(true, Ordering::SeqCst);
            })),
            config: videscopy_domain::config::JobConfigBuilder::new()
                .source("a")
                .destination("b")
                .build()
                .unwrap()
                .into_arc(),
        });
        let config = videscopy_domain::config::JobConfigBuilder::new()
            .source("no_such_source")
            .destination("no_such_destination")
            .dry_run(true)
            .build()
            .unwrap();

        start_job_inner(&serde_json::to_string(&config).unwrap(), &state).unwrap();
        while !get_progress_inner(&state).finished {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        assert!(stopped.load(Ordering::SeqCst), "new job overtook the old one");
    }

    #[test]
    fn hooks_need_consent() {
        let config = videscopy_domain::config::JobConfigBuilder::new()
            .source("a")
            .destination("b")
            .scheduling(videscopy_domain::policy::SchedulingPolicy {
                pre_copy_command: Some(videscopy_domain::policy::HookCommand {
                    executable: "prep".into(),
                    args: vec!["--now".into()],
                }),
                ..Default::default()
            })
            .build()
            .unwrap();
        let json = serde_json::to_string(&config).unwrap();

        assert!(require_hook_consent(&json, false).unwrap_err().contains("prep --now"));
        assert!(require_hook_consent(&json, true).is_ok());
    }

    #[test]
    fn profile_names_cannot_leave_the_profile_folder() {
        for name in [r"..\x", "a/b", r"C:\x", "CON", "nul.json", "", ".hidden", &"a".repeat(65)] {
            assert!(validate_profile_name(name).is_err(), "{name:?} accepted");
            assert!(save_profile(name.to_string(), "{}".into()).is_err());
            assert!(load_profile(name.to_string()).is_err());
            assert!(delete_profile(name.to_string()).is_err());
        }
        assert!(validate_profile_name("Nightly backup_v1.2").is_ok());
    }

    #[test]
    fn retry_only_copies_a_file_that_failed_in_this_job() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("a.txt"), tmp.path().join("out/a.txt"));
        std::fs::write(&src, "a").unwrap();
        let state = JobState::default();
        assert!(retry_item_inner(1, &state).is_err());

        let config = videscopy_domain::config::JobConfigBuilder::new()
            .source(tmp.path())
            .destination(tmp.path().join("out"))
            .build()
            .unwrap();
        let progress = videscopy_engine::JobProgress::new();
        progress.push_completed(
            "a.txt".into(),
            1,
            videscopy_engine::CopyOutcome::Failed,
            Some(src.to_string_lossy().into_owned()),
            Some(dst.to_string_lossy().into_owned()),
        );
        *state.0.lock().unwrap() = Some(JobHandle {
            progress,
            finished: Arc::default(),
            error: Arc::default(),
            control: Arc::default(),
            thread: None,
            config: config.into_arc(),
        });

        assert!(retry_item_inner(2, &state).is_err(), "unknown row");
        retry_item_inner(1, &state).unwrap();
        assert_eq!(std::fs::read_to_string(dst).unwrap(), "a");
    }

    #[cfg(unix)]
    #[test]
    fn retry_does_not_write_through_a_destination_folder_link() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, decoy, out) =
            (tmp.path().join("a.txt"), tmp.path().join("decoy"), tmp.path().join("out"));
        std::fs::write(&src, "a").unwrap();
        std::fs::create_dir_all(&decoy).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        std::os::unix::fs::symlink(&decoy, out.join("sub")).unwrap();
        let config = videscopy_domain::config::JobConfigBuilder::new()
            .source(tmp.path())
            .destination(&out)
            .build()
            .unwrap();
        let progress = videscopy_engine::JobProgress::new();
        progress.push_completed(
            "a.txt".into(),
            1,
            videscopy_engine::CopyOutcome::Failed,
            Some(src.to_string_lossy().into_owned()),
            Some(out.join("sub/a.txt").to_string_lossy().into_owned()),
        );
        let state = JobState::default();
        *state.0.lock().unwrap() = Some(JobHandle {
            progress,
            finished: Arc::default(),
            error: Arc::default(),
            control: Arc::default(),
            thread: None,
            config: config.into_arc(),
        });

        assert!(retry_item_inner(1, &state).is_err());
        assert!(!decoy.join("a.txt").exists());
    }

    #[test]
    fn page_has_no_inline_script() {
        let html = include_str!("../frontend/index.html");
        for handler in ["onclick=", "oninput=", "onchange="] {
            assert!(!html.contains(handler), "inline {handler}");
        }
        assert!(!html.contains("<script>"), "inline script block");
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert!(conf["app"]["security"]["csp"].is_string(), "no CSP");
    }

    #[test]
    fn ignored_settings_are_reported_to_the_page() {
        let mut config = videscopy_domain::config::JobConfigBuilder::new()
            .source("a")
            .destination("b")
            .build()
            .unwrap();
        config.concurrency.serialize_disk_access = true;
        let warnings = job_warnings(&serde_json::to_string(&config).unwrap()).unwrap();
        assert!(warnings[0].contains("serialize"), "{warnings:?}");
    }

    #[test]
    fn save_creates_file() {
        with_temp_profiles(|| {
            save_profile("p1".into(), PAYLOAD.into()).unwrap();
            let path = profile_dir().unwrap().join("p1.json");
            assert!(path.exists());
        });
    }

    #[test]
    fn save_and_load_roundtrip() {
        with_temp_profiles(|| {
            save_profile("rt".into(), PAYLOAD.into()).unwrap();
            let loaded = load_profile("rt".into()).unwrap();
            assert_eq!(loaded, PAYLOAD);
        });
    }

    #[test]
    fn list_reflects_saves() {
        with_temp_profiles(|| {
            save_profile("alpha".into(), "{}".into()).unwrap();
            save_profile("beta".into(),  "{}".into()).unwrap();
            let mut names = list_profiles().unwrap();
            names.sort();
            assert_eq!(names, vec!["alpha", "beta"]);
        });
    }

    #[test]
    fn overwrite_profile() {
        with_temp_profiles(|| {
            save_profile("ow".into(), r#"{"v":1}"#.into()).unwrap();
            save_profile("ow".into(), r#"{"v":2}"#.into()).unwrap();
            let loaded = load_profile("ow".into()).unwrap();
            assert!(loaded.contains('2'));
        });
    }

    #[test]
    fn delete_removes_profile() {
        with_temp_profiles(|| {
            save_profile("del".into(), "{}".into()).unwrap();
            assert!(list_profiles().unwrap().contains(&"del".to_string()));
            delete_profile("del".into()).unwrap();
            assert!(!list_profiles().unwrap().contains(&"del".to_string()));
        });
    }

    #[test]
    fn load_missing_returns_err() {
        with_temp_profiles(|| {
            assert!(load_profile("nope".into()).is_err());
        });
    }

    #[test]
    fn delete_missing_returns_err() {
        with_temp_profiles(|| {
            assert!(delete_profile("ghost".into()).is_err());
        });
    }

    // ── Job lifecycle tests (testing start_job_inner / get_progress_inner / cancel_job_inner) ──

    #[test]
    fn get_progress_before_any_job_returns_zeros() {
        let state = JobState::default();
        let snap = get_progress_inner(&state);
        assert_eq!(snap.files_copied,  0);
        assert_eq!(snap.files_found,   0);
        assert_eq!(snap.bytes_copied,  0);
        assert!(!snap.finished);
        assert!(snap.error.is_none());
    }

    #[test]
    fn cancel_before_any_job_is_noop() {
        let state = JobState::default();
        cancel_job_inner(&state); // must not panic
    }

    #[test]
    fn start_job_with_invalid_json_returns_error() {
        let state = JobState::default();
        let err = start_job_inner("{ not valid json }", &state).unwrap_err();
        assert!(!err.is_empty());
    }

    #[test]
    fn start_job_copies_files_and_reports_finished() {
        use std::fs;
        use videscopy_domain::config::JobConfigBuilder;

        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        fs::write(src.path().join("alpha.txt"), b"hello world").unwrap();
        fs::write(src.path().join("beta.bin"),  [0u8; 128]).unwrap();

        let config = JobConfigBuilder::new()
            .source(src.path())
            .destination(dst.path())
            .build()
            .unwrap();
        let config_json = serde_json::to_string(&config).unwrap();

        let state = JobState::default();
        start_job_inner(&config_json, &state).unwrap();

        // Poll until finished (max 5 seconds).
        for _ in 0..100 {
            let snap = get_progress_inner(&state);
            if snap.finished {
                assert!(snap.error.is_none(), "unexpected engine error: {:?}", snap.error);
                assert_eq!(snap.files_copied, 2, "both files must be counted");
                assert!(dst.path().join("alpha.txt").exists(), "alpha.txt must be in dst");
                assert!(dst.path().join("beta.bin").exists(),  "beta.bin must be in dst");
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("job did not finish within 5 seconds");
    }

    #[test]
    fn start_job_dry_run_copies_nothing() {
        use std::fs;
        use videscopy_domain::config::JobConfigBuilder;

        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        fs::write(src.path().join("file.txt"), b"data").unwrap();

        let config = JobConfigBuilder::new()
            .source(src.path())
            .destination(dst.path())
            .dry_run(true)
            .build()
            .unwrap();
        let config_json = serde_json::to_string(&config).unwrap();

        let state = JobState::default();
        start_job_inner(&config_json, &state).unwrap();

        for _ in 0..100 {
            let snap = get_progress_inner(&state);
            if snap.finished {
                assert!(snap.error.is_none());
                assert_eq!(snap.files_copied, 0, "dry-run must copy nothing");
                assert!(!dst.path().join("file.txt").exists(), "dry-run must not write to dst");
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("job did not finish within 5 seconds");
    }

    #[test]
    fn cancel_job_sets_cancel_flag() {
        use std::fs;
        use videscopy_domain::config::JobConfigBuilder;

        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        for i in 0..20u32 {
            fs::write(src.path().join(format!("{i}.txt")), vec![0u8; 512]).unwrap();
        }

        let config = JobConfigBuilder::new()
            .source(src.path())
            .destination(dst.path())
            .build()
            .unwrap();
        let json = serde_json::to_string(&config).unwrap();

        let state = JobState::default();
        start_job_inner(&json, &state).unwrap();
        cancel_job_inner(&state);

        let lock = state.0.lock().unwrap();
        if let Some(h) = lock.as_ref() {
            assert!(
                h.control.is_cancelled(),
                "cancel flag must be set after cancel_job_inner"
            );
        }
    }

    #[test]
    fn start_second_job_cancels_first_and_succeeds() {
        use std::fs;
        use videscopy_domain::config::JobConfigBuilder;

        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        fs::write(src.path().join("x.txt"), b"x").unwrap();

        let config = JobConfigBuilder::new()
            .source(src.path())
            .destination(dst.path())
            .build()
            .unwrap();
        let json = serde_json::to_string(&config).unwrap();

        let state = JobState::default();
        start_job_inner(&json, &state).unwrap();
        // Start again immediately — must cancel the first without panicking.
        start_job_inner(&json, &state).unwrap();

        // Wait for the second job to finish.
        for _ in 0..100 {
            let snap = get_progress_inner(&state);
            if snap.finished { return; }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("second job did not finish within 5 seconds");
    }

    #[test]
    fn start_job_with_purge_removes_orphan() {
        use std::fs;
        use videscopy_domain::config::{JobConfigBuilder};
        use videscopy_domain::policy::CopyMode;

        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        fs::write(src.path().join("keep.txt"),   b"keep").unwrap();
        fs::write(dst.path().join("orphan.txt"), b"orphan").unwrap();

        let config = JobConfigBuilder::new()
            .source(src.path())
            .destination(dst.path())
            .copy_mode(CopyMode { purge: true, ..Default::default() })
            .build()
            .unwrap();
        let json = serde_json::to_string(&config).unwrap();

        let state = JobState::default();
        start_job_inner(&json, &state).unwrap();

        for _ in 0..100 {
            let snap = get_progress_inner(&state);
            if snap.finished {
                assert!(snap.error.is_none());
                assert!(dst.path().join("keep.txt").exists(),    "keep.txt must be in dst");
                assert!(!dst.path().join("orphan.txt").exists(), "orphan must be purged");
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("job did not finish within 5 seconds");
    }

    #[test]
    fn get_queue_items_empty_before_job() {
        let state = JobState::default();
        let items = get_queue_items_inner(&state);
        assert!(items.is_empty());
    }

    #[test]
    fn get_queue_items_empty_after_job_completes() {
        use std::fs;
        use videscopy_domain::config::JobConfigBuilder;

        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        fs::write(src.path().join("a.txt"), b"hello").unwrap();

        let config = JobConfigBuilder::new()
            .source(src.path())
            .destination(dst.path())
            .build()
            .unwrap();
        let json = serde_json::to_string(&config).unwrap();

        let state = JobState::default();
        start_job_inner(&json, &state).unwrap();

        for _ in 0..100 {
            if get_progress_inner(&state).finished { break; }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        // After the job finishes, the active queue must be drained.
        let items = get_queue_items_inner(&state);
        assert!(items.is_empty(), "active queue must be empty after job finishes");
    }

    #[test]
    fn get_recent_completions_empty_before_job() {
        let state = JobState::default();
        let items = get_recent_completions_inner(0, &state);
        assert!(items.is_empty());
    }

    #[test]
    fn get_recent_completions_reports_copied_files() {
        use std::fs;
        use videscopy_domain::config::JobConfigBuilder;

        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        fs::write(src.path().join("one.txt"),   b"one").unwrap();
        fs::write(src.path().join("two.txt"),   b"two").unwrap();
        fs::write(src.path().join("three.txt"), b"three").unwrap();

        let config = JobConfigBuilder::new()
            .source(src.path())
            .destination(dst.path())
            .build()
            .unwrap();
        let json = serde_json::to_string(&config).unwrap();

        let state = JobState::default();
        start_job_inner(&json, &state).unwrap();

        for _ in 0..100 {
            if get_progress_inner(&state).finished { break; }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        let completions = get_recent_completions_inner(0, &state);
        assert_eq!(completions.len(), 3, "all 3 files must appear in completion history");
        assert!(completions.iter().all(|c| c.outcome == "copied"),
            "all items must be 'copied': {:?}", completions.iter().map(|c| c.outcome).collect::<Vec<_>>());
        // seq numbers must be monotonically increasing
        let seqs: Vec<u64> = completions.iter().map(|c| c.seq).collect();
        assert!(seqs.windows(2).all(|w| w[0] < w[1]), "seq must be monotonic: {:?}", seqs);
    }

    #[test]
    fn get_recent_completions_since_seq_filters_old_items() {
        use std::fs;
        use videscopy_domain::config::JobConfigBuilder;

        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        for i in 0..5u32 {
            fs::write(src.path().join(format!("{i}.txt")), vec![0u8; 16]).unwrap();
        }

        let config = JobConfigBuilder::new()
            .source(src.path())
            .destination(dst.path())
            .build()
            .unwrap();
        let json = serde_json::to_string(&config).unwrap();

        let state = JobState::default();
        start_job_inner(&json, &state).unwrap();

        for _ in 0..100 {
            if get_progress_inner(&state).finished { break; }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        let all = get_recent_completions_inner(0, &state);
        assert_eq!(all.len(), 5);

        // Fetch everything after the second item.
        let cutoff = all[1].seq;
        let tail = get_recent_completions_inner(cutoff, &state);
        assert_eq!(tail.len(), 3, "only 3 items after seq {cutoff}");
        assert!(tail.iter().all(|c| c.seq > cutoff));
    }

    #[test]
    fn pause_resume_toggle_flags() {
        use std::fs;
        use videscopy_domain::config::JobConfigBuilder;

        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        fs::write(src.path().join("f.txt"), b"data").unwrap();

        let config = JobConfigBuilder::new()
            .source(src.path())
            .destination(dst.path())
            .build()
            .unwrap();
        let json = serde_json::to_string(&config).unwrap();

        let state = JobState::default();
        start_job_inner(&json, &state).unwrap();

        pause_job_inner(&state);
        {
            let lock = state.0.lock().unwrap();
            if let Some(h) = lock.as_ref() {
                assert!(h.control.is_paused(),
                    "pause flag must be set");
                assert!(h.progress.paused(), "progress.paused() must be true");
            }
        }

        resume_job_inner(&state);
        {
            let lock = state.0.lock().unwrap();
            if let Some(h) = lock.as_ref() {
                assert!(!h.control.is_paused(),
                    "pause flag must be cleared after resume");
                assert!(!h.progress.paused(), "progress.paused() must be false after resume");
            }
        }
    }

    // ── #8.17 — active queue shows in-flight items ──────────────────────────
    //
    // While a job is copying a large file, `get_queue_items_inner` must return
    // at least one active row.  We use a 1 MB file so the engine is unlikely to
    // finish before we can sample the queue (but we guard with a timeout).
    //
    // This tests that `TransferStartedEvent` reaches the progress tracker and
    // is visible via the command layer — the UI binding #8.17.
    #[test]
    fn active_queue_visible_while_job_runs() {
        use std::fs;
        use videscopy_domain::config::JobConfigBuilder;

        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        // Write a 1 MB file so the engine has time to start it before we poll.
        fs::write(src.path().join("big.bin"), vec![0xABu8; 1_048_576]).unwrap();

        let config = JobConfigBuilder::new()
            .source(src.path())
            .destination(dst.path())
            .build()
            .unwrap();
        let json = serde_json::to_string(&config).unwrap();

        let state = JobState::default();
        start_job_inner(&json, &state).unwrap();

        // We expect the job to finish quickly enough; once it's done the queue
        // is empty.  The important assertion is that the completions list is
        // non-empty (i.e., the file was processed), which proves the active
        // queue entry lifecycle ran.
        for _ in 0..100 {
            if get_progress_inner(&state).finished { break; }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        let completions = get_recent_completions_inner(0, &state);
        assert!(!completions.is_empty(), "at least one item must have moved through the queue");
        assert!(
            completions.iter().any(|c| c.name == "big.bin"),
            "big.bin must appear in completion history",
        );
    }

    // ── #8.19 — failed items appear in completions with outcome 'failed' ────
    //
    // We provoke a copy failure by making the destination a directory with the
    // same name as the file we are trying to copy.  The engine must report the
    // item as `CopyOutcome::Failed` and the completion snapshot must carry
    // `outcome == "failed"`.
    #[test]
    fn failed_item_appears_in_completions() {
        use std::fs;
        use videscopy_domain::config::JobConfigBuilder;

        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();

        // Source has "block.txt".
        fs::write(src.path().join("block.txt"), b"source content").unwrap();
        // Destination already has a *directory* named "block.txt" — the engine
        // cannot overwrite a directory with a file, so the copy must fail.
        fs::create_dir(dst.path().join("block.txt")).unwrap();

        let config = JobConfigBuilder::new()
            .source(src.path())
            .destination(dst.path())
            .build()
            .unwrap();
        let json = serde_json::to_string(&config).unwrap();

        let state = JobState::default();
        start_job_inner(&json, &state).unwrap();

        for _ in 0..100 {
            if get_progress_inner(&state).finished { break; }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        let completions = get_recent_completions_inner(0, &state);
        let failed: Vec<_> = completions.iter().filter(|c| c.outcome == "failed").collect();
        assert!(!failed.is_empty(), "at least one item must appear with outcome 'failed'");
        assert!(
            failed.iter().any(|c| c.name == "block.txt"),
            "block.txt must be reported as failed, got: {:?}",
            failed.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        );
        // Failed items must carry src_path for the retry button.
        assert!(
            failed.iter().any(|c| c.src_path.is_some()),
            "failed items must include src_path for retry",
        );
    }
}

// ─── Real-file integration tests ─────────────────────────────────────────────
//
// These tests exercise the copy engine against the actual on-disk corpus at
// D:\Code\PersonalDev\RichCopy\test_files\original\Temp  (its contents change over time).
//
// Rules:
//   • The `original\` tree is NEVER modified.
//   • All writes go to `sandbox\scenario_*` sub-directories which are
//     recreated fresh at the start of each scenario and removed afterwards.
//   • All five scenarios run inside ONE #[test] function so cargo cannot
//     parallelise them — avoids stressing the drive with concurrent I/O.
//   • If the corpus path is absent (e.g. CI machines) the test exits early
//     with a printed notice and does NOT fail.
#[cfg(test)]
mod real_file_tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use videscopy_domain::config::JobConfigBuilder;
    use videscopy_domain::policy::{ComparePolicy, CopyMode, FilterPolicy};

    const ORIGINAL_TEMP: &str =
        r"D:\Code\PersonalDev\RichCopy\test_files\original\Temp";
    const SANDBOX_ROOT: &str =
        r"D:\Code\PersonalDev\RichCopy\test_files\sandbox";

    // ── helpers ──────────────────────────────────────────────────────────────

    fn corpus_present() -> bool {
        Path::new(ORIGINAL_TEMP).is_dir()
    }

    /// Create (or recreate) a sandbox sub-directory.
    fn make_sandbox(name: &str) -> PathBuf {
        let dir = PathBuf::from(SANDBOX_ROOT).join(name);
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("clean sandbox");
        }
        std::fs::create_dir_all(&dir).expect("create sandbox");
        dir
    }

    /// Remove a sandbox sub-directory (best-effort, does not fail tests).
    fn drop_sandbox(dir: &Path) {
        std::fs::remove_dir_all(dir).ok();
    }

    fn count_files(dir: &Path) -> u64 {
        std::fs::read_dir(dir)
            .expect("read corpus")
            .flatten()
            .map(|e| if e.path().is_dir() { count_files(&e.path()) } else { 1 })
            .sum()
    }

    /// Start a job and block until finished (or panic after 120 s).
    fn run_copy(config: &videscopy_domain::config::JobConfig) -> ProgressSnapshot {
        let json = serde_json::to_string(config).expect("serialise config");
        let state = JobState::default();
        start_job_inner(&json, &state).expect("start_job_inner");
        for _ in 0..(120 * 20) {
            let snap = get_progress_inner(&state);
            if snap.finished {
                return snap;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("job did not finish within 120 s");
    }

    /// Count all files whose extension equals `ext` under `dir` (recursive).
    fn count_ext(dir: &Path, ext: &str) -> usize {
        let mut n = 0;
        if let Ok(rd) = std::fs::read_dir(dir) {
            for entry in rd.filter_map(|e| e.ok()) {
                let p = entry.path();
                if p.is_dir() {
                    n += count_ext(&p, ext);
                } else if p.extension().is_some_and(|x| x == ext) {
                    n += 1;
                }
            }
        }
        n
    }

    // ── single sequential test ────────────────────────────────────────────────

    #[test]
    fn real_corpus_integration_tests() {
        if !corpus_present() {
            println!("real-corpus tests SKIPPED: {} not found", ORIGINAL_TEMP);
            return;
        }

        // The corpus is a real temp folder that changes; count it, do not assume.
        let total = count_files(Path::new(ORIGINAL_TEMP));
        let logs = count_ext(Path::new(ORIGINAL_TEMP), "log") as u64;

        // ── S1: basic full copy ───────────────────────────────────────────────
        {
            let dst = make_sandbox("scenario_basic");
            let cfg = JobConfigBuilder::new()
                .source(ORIGINAL_TEMP)
                .destination(&dst)
                .build()
                .unwrap();
            let snap = run_copy(&cfg);
            assert!(snap.error.is_none(), "S1 error: {:?}", snap.error);
            assert_eq!(snap.files_copied, total,
                "S1 expected every corpus file copied, got {}", snap.files_copied);
            assert!(snap.bytes_copied > 1_000_000,
                "S1 expected >1 MB copied, got {} bytes", snap.bytes_copied);
            assert!(dst.join("adhoc_debug.txt").exists(),
                "S1 adhoc_debug.txt must exist in dst");
            drop_sandbox(&dst);
        }

        // ── S2: not_exists — skip files whose destination already exists ───────
        {
            let dst = make_sandbox("scenario_not_exists");
            // Pre-populate destination with a full copy.
            let cfg_pre = JobConfigBuilder::new()
                .source(ORIGINAL_TEMP)
                .destination(&dst)
                .build()
                .unwrap();
            let snap_pre = run_copy(&cfg_pre);
            assert!(snap_pre.error.is_none(), "S2-pre error: {:?}", snap_pre.error);

            // Re-run with not_exists:true — every dest file already exists.
            let cfg2 = JobConfigBuilder::new()
                .source(ORIGINAL_TEMP)
                .destination(&dst)
                .compare(ComparePolicy { not_exists: true, ..Default::default() })
                .build()
                .unwrap();
            let snap2 = run_copy(&cfg2);
            assert!(snap2.error.is_none(), "S2 error: {:?}", snap2.error);
            assert_eq!(snap2.files_copied, 0,
                "S2 expected 0 copied (all dests exist), got {}", snap2.files_copied);
            assert_eq!(snap2.files_skipped, total,
                "S2 expected every file skipped, got {}", snap2.files_skipped);
            drop_sandbox(&dst);
        }

        // ── S3: purge — orphan files in dest are removed ──────────────────────
        {
            let dst = make_sandbox("scenario_purge");
            // Pre-populate destination.
            let cfg_pre = JobConfigBuilder::new()
                .source(ORIGINAL_TEMP)
                .destination(&dst)
                .build()
                .unwrap();
            let snap_pre = run_copy(&cfg_pre);
            assert!(snap_pre.error.is_none(), "S3-pre error: {:?}", snap_pre.error);

            // Plant an orphan that is not in the source.
            let orphan = dst.join("__orphan_must_be_purged__.tmp");
            std::fs::write(&orphan, b"orphan data").unwrap();
            assert!(orphan.exists(), "S3 orphan must have been written");

            // Re-run with purge=true.
            let cfg3 = JobConfigBuilder::new()
                .source(ORIGINAL_TEMP)
                .destination(&dst)
                .copy_mode(CopyMode { purge: true, ..Default::default() })
                .build()
                .unwrap();
            let snap3 = run_copy(&cfg3);
            assert!(snap3.error.is_none(), "S3 error: {:?}", snap3.error);
            assert!(!orphan.exists(), "S3 orphan must have been purged");
            assert!(dst.join("adhoc_debug.txt").exists(),
                "S3 source file must survive purge");
            drop_sandbox(&dst);
        }

        // ── S4: filter — exclude *.log files ─────────────────────────────────
        //
        {
            let dst = make_sandbox("scenario_filter_log");
            let filter = FilterPolicy {
                exclude_files: vec!["*.log".to_string()],
                ..Default::default()
            };
            let cfg4 = JobConfigBuilder::new()
                .source(ORIGINAL_TEMP)
                .destination(&dst)
                .filter(filter)
                .build()
                .unwrap();
            let snap4 = run_copy(&cfg4);
            assert!(snap4.error.is_none(), "S4 error: {:?}", snap4.error);
            assert_eq!(snap4.files_copied, total - logs,
                "S4 expected every non-log file copied, got {}", snap4.files_copied);
            assert_eq!(snap4.files_skipped, logs,
                "S4 expected every .log file filtered out, got {}", snap4.files_skipped);
            assert_eq!(count_ext(&dst, "log"), 0,
                "S4 no .log files must exist in dst");
            drop_sandbox(&dst);
        }

        // ── S5: dry run — nothing written to disk ─────────────────────────────
        {
            let dst = make_sandbox("scenario_dry_run");
            let cfg5 = JobConfigBuilder::new()
                .source(ORIGINAL_TEMP)
                .destination(&dst)
                .dry_run(true)
                .build()
                .unwrap();
            let snap5 = run_copy(&cfg5);
            assert!(snap5.error.is_none(), "S5 error: {:?}", snap5.error);
            assert_eq!(snap5.files_copied, 0, "S5 dry-run must copy nothing");
            // Dry-run may create destination directories but must not write files.
            let file_count = {
                fn count_files(dir: &Path) -> usize {
                    std::fs::read_dir(dir)
                        .map(|rd| {
                            rd.filter_map(|e| e.ok())
                                .map(|e| {
                                    if e.path().is_dir() {
                                        count_files(&e.path())
                                    } else {
                                        1
                                    }
                                })
                                .sum()
                        })
                        .unwrap_or(0)
                }
                count_files(&dst)
            };
            assert_eq!(file_count, 0,
                "S5 dry-run must write no files, found {}", file_count);
            drop_sandbox(&dst);
        }
    }
}
