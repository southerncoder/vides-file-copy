//! Profile management: save/load/list/show named `JobConfig` profiles.
//!
//! Profiles are stored as JSON files in `%APPDATA%\videscopy\profiles\` on Windows
//! and `~/.config/videscopy/profiles/` on Unix-like systems.

use std::path::PathBuf;

use anyhow::{Context, Result};

use videscopy_domain::config::JobConfig;

/// Return the directory where profiles are stored, creating it if absent.
///
/// The env-var `VIDESCOPY_PROFILE_DIR` overrides the default location; this is
/// used in integration tests to redirect writes to a temporary directory.
pub fn profile_dir() -> Result<PathBuf> {
    if let Ok(override_dir) = std::env::var("VIDESCOPY_PROFILE_DIR") {
        let dir = PathBuf::from(override_dir);
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("creating profile directory {}", dir.display()))?;
        return Ok(dir);
    }
    let base = dirs::config_dir()
        .ok_or_else(|| anyhow::anyhow!("cannot determine config directory"))?;
    let dir = base.join("videscopy").join("profiles");
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("creating profile directory {}", dir.display()))?;
    Ok(dir)
}

fn profile_path(dir: &std::path::Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.json"))
}

/// Save `config` as a named profile. Overwrites any existing profile with that name.
pub fn save(name: &str, config: &JobConfig) -> Result<()> {
    let dir = profile_dir()?;
    let path = profile_path(&dir, name);
    let json = serde_json::to_string_pretty(config)
        .context("serializing config to JSON")?;
    std::fs::write(&path, json)
        .with_context(|| format!("writing profile to {}", path.display()))?;
    println!("Profile '{}' saved to {}", name, path.display());
    Ok(())
}

/// Load and return a named profile.
pub fn load(name: &str) -> Result<JobConfig> {
    let dir = profile_dir()?;
    let path = profile_path(&dir, name);
    let json = std::fs::read_to_string(&path)
        .with_context(|| format!("reading profile from {}", path.display()))?;
    let config: JobConfig = serde_json::from_str(&json)
        .with_context(|| format!("parsing profile '{name}'"))?;
    Ok(config)
}

/// List all saved profile names.
pub fn list() -> Result<Vec<String>> {
    let dir = profile_dir()?;
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .with_context(|| format!("reading profile directory {}", dir.display()))?
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) == Some("json") {
                p.file_stem()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_owned())
            } else {
                None
            }
        })
        .collect();
    names.sort();
    Ok(names)
}

/// Print a profile in human-readable form.
pub fn show(name: &str) -> Result<()> {
    let config = load(name)?;
    let json = serde_json::to_string_pretty(&config).context("serializing config")?;
    println!("{json}");
    Ok(())
}

/// Delete a named profile.
pub fn delete(name: &str) -> Result<()> {
    let dir = profile_dir()?;
    let path = profile_path(&dir, name);
    std::fs::remove_file(&path)
        .with_context(|| format!("deleting profile '{}' ({})", name, path.display()))?;
    println!("Profile '{}' deleted.", name);
    Ok(())
}
