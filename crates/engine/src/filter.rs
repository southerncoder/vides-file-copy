//! FilterPolicy evaluation — name-glob and attribute-based file/dir filtering.
//!
//! Rules (confirmed by EXP-01 and EXP-02):
//!  - Include globs (`include_files`) define the candidate set. When absent, all files qualify.
//!  - Exclude globs (`exclude_files`) remove files from the candidate set. Takes priority.
//!  - Multiple `/IF*` attribute flags use OR semantics: any matching attribute is sufficient.
//!  - Attribute exclude (`/EF*`) uses OR semantics: matching any excluded attribute bars the file.
//!  - Directory exclusion (`exclude_dirs`) is glob-matched against the directory *name only*.

use videcopy_domain::policy::{AttributeFilter, FilterPolicy};
use videcopy_fs_adapter::walk::WalkEntry;

// ── Windows file attribute constants ─────────────────────────────────────────
const ATTR_READONLY: u32 = 0x0001;
const ATTR_HIDDEN: u32 = 0x0002;
const ATTR_SYSTEM: u32 = 0x0004;
const ATTR_ARCHIVE: u32 = 0x0020;
const ATTR_COMPRESSED: u32 = 0x0800;
const ATTR_NOT_INDEXED: u32 = 0x2000;
const ATTR_ENCRYPTED: u32 = 0x4000;
const ATTR_TEMPORARY: u32 = 0x0100;
const ATTR_OFFLINE: u32 = 0x1000;

/// Returns `true` when the file represented by `entry` should be copied,
/// given the active `FilterPolicy`.
pub fn should_include_file(entry: &WalkEntry, policy: &FilterPolicy) -> bool {
    let name = entry
        .path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");

    // ── Name-based include ────────────────────────────────────────────────────
    if !policy.include_files.is_empty() {
        if !policy.include_files.iter().any(|p| glob_match(p, name)) {
            return false; // not in the include candidate set
        }
    }

    // ── Attribute-based include (OR) ─────────────────────────────────────────
    let attrs = entry.file_attributes;
    if attrs_filter_active(&policy.include_file_attrs) {
        if !attrs_match_any(&policy.include_file_attrs, attrs) {
            return false; // no matching attribute → excluded
        }
    }

    // ── Name-based exclude (takes priority over include) ──────────────────────
    if policy.exclude_files.iter().any(|p| glob_match(p, name)) {
        return false;
    }

    // ── Attribute-based exclude (OR) ─────────────────────────────────────────
    if attrs_match_any(&policy.exclude_file_attrs, attrs) {
        return false;
    }

    // ── Date-range filters ────────────────────────────────────────────────────
    let mtime = entry.modified_secs;
    if let Some(after) = policy.include_after {
        if mtime < after {
            return false;
        }
    }
    if let Some(before) = policy.include_before {
        if mtime > before {
            return false;
        }
    }
    if let Some(after) = policy.exclude_after {
        if mtime > after {
            return false;
        }
    }
    if let Some(before) = policy.exclude_before {
        if mtime < before {
            return false;
        }
    }

    true
}

/// Returns `true` when a directory should be descended into and created in dst.
pub fn should_include_dir(entry: &WalkEntry, policy: &FilterPolicy) -> bool {
    let dir_name = entry
        .path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");

    // Directory include glob: if set, directory must match to be traversed.
    if !policy.include_dirs.is_empty() {
        if !policy.include_dirs.iter().any(|p| glob_match(p, dir_name)) {
            return false;
        }
    }

    // Directory exclude glob.
    if policy.exclude_dirs.iter().any(|p| glob_match(p, dir_name)) {
        return false;
    }

    // Attribute-based include (OR): if any include attr bit is set, the directory
    // must match at least one of them to be traversed.
    let attrs = entry.file_attributes;
    if attrs_filter_active(&policy.include_dir_attrs) {
        if !attrs_match_any(&policy.include_dir_attrs, attrs) {
            return false;
        }
    }

    // Attribute-based exclude (OR): matching any excluded attribute bars the directory.
    if attrs_match_any(&policy.exclude_dir_attrs, attrs) {
        return false;
    }

    true
}

/// Case-insensitive glob match: `*` matches any sequence, `?` matches one char.
/// Matches against the full `text` string (no path separators involved).
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern = pattern.as_bytes();
    let text = text.as_bytes();

    let mut pi = 0usize;
    let mut ti = 0usize;
    // Backtracking state for `*`.
    let mut star_pi = usize::MAX;
    let mut star_ti = 0usize;

    loop {
        if ti < text.len() {
            if pi < pattern.len() {
                match pattern[pi] {
                    b'?' => {
                        pi += 1;
                        ti += 1;
                    }
                    b'*' => {
                        star_pi = pi;
                        star_ti = ti;
                        pi += 1; // skip `*`, try matching empty
                    }
                    c => {
                        if c.to_ascii_lowercase() == text[ti].to_ascii_lowercase() {
                            pi += 1;
                            ti += 1;
                        } else if star_pi != usize::MAX {
                            // Backtrack: let `*` consume one more char.
                            star_ti += 1;
                            ti = star_ti;
                            pi = star_pi + 1;
                        } else {
                            return false;
                        }
                    }
                }
            } else if star_pi != usize::MAX {
                star_ti += 1;
                ti = star_ti;
                pi = star_pi + 1;
            } else {
                return false;
            }
        } else {
            // Text exhausted — consume remaining `*` in pattern.
            while pi < pattern.len() && pattern[pi] == b'*' {
                pi += 1;
            }
            return pi == pattern.len();
        }
    }
}

/// Whether any bit in `filter` is set (i.e. the filter is active at all).
fn attrs_filter_active(filter: &AttributeFilter) -> bool {
    filter.readonly
        || filter.hidden
        || filter.system
        || filter.archive
        || filter.compressed
        || filter.not_indexed
        || filter.encrypted
        || filter.temporary
        || filter.offline
}

/// Returns `true` if the file's attribute bitmask matches ANY of the enabled
/// bits in `filter` (OR semantics — confirmed by EXP-02).
fn attrs_match_any(filter: &AttributeFilter, attrs: u32) -> bool {
    (filter.readonly && attrs & ATTR_READONLY != 0)
        || (filter.hidden && attrs & ATTR_HIDDEN != 0)
        || (filter.system && attrs & ATTR_SYSTEM != 0)
        || (filter.archive && attrs & ATTR_ARCHIVE != 0)
        || (filter.compressed && attrs & ATTR_COMPRESSED != 0)
        || (filter.not_indexed && attrs & ATTR_NOT_INDEXED != 0)
        || (filter.encrypted && attrs & ATTR_ENCRYPTED != 0)
        || (filter.temporary && attrs & ATTR_TEMPORARY != 0)
        || (filter.offline && attrs & ATTR_OFFLINE != 0)
}

#[cfg(test)]
mod tests {
    use super::glob_match;

    #[test]
    fn star_matches_any() {
        assert!(glob_match("*.txt", "hello.txt"));
        assert!(!glob_match("*.txt", "hello.log"));
    }

    #[test]
    fn tilde_star_glob() {
        assert!(glob_match("~*.tmp", "~lockfile.tmp"));
        assert!(!glob_match("~*.tmp", "lockfile.tmp"));
    }

    #[test]
    fn temp_star_dir() {
        assert!(glob_match("temp*", "tempdir"));
        assert!(glob_match("temp*", "temp"));
        assert!(!glob_match("temp*", "nottemp"));
    }

    #[test]
    fn question_mark() {
        assert!(glob_match("log??.txt", "log01.txt"));
        assert!(!glob_match("log??.txt", "log1.txt"));
    }

    #[test]
    fn case_insensitive() {
        assert!(glob_match("*.TXT", "readme.txt"));
        assert!(glob_match("README.*", "readme.txt"));
    }

    #[test]
    fn exact_match() {
        assert!(glob_match("readme.txt", "readme.txt"));
        assert!(!glob_match("readme.txt", "readme.md"));
    }

    // ── Phase 8 (#8.9) — CHM examples from hid_option_include.htm ────────────

    #[test]
    fn chm_readme_star_matches_any_extension() {
        // "readme.*" must match readme.txt, readme.doc, readme.
        assert!(glob_match("readme.*", "readme.txt"),  "readme.txt");
        assert!(glob_match("readme.*", "readme.doc"),  "readme.doc");
        assert!(glob_match("readme.*", "readme."),     "readme. (empty ext)");
        // must NOT match xreadme.txt (prefix mismatch)
        assert!(!glob_match("readme.*", "xreadme.txt"), "xreadme.txt should not match");
    }

    #[test]
    fn chm_readme_tx_question_single_char() {
        // "readme.tx?" must match readme.txt and readme.txz
        assert!(glob_match("readme.tx?", "readme.txt"), "readme.txt");
        assert!(glob_match("readme.tx?", "readme.txz"), "readme.txz");
        // must NOT match readme.tx  (missing the char that ? requires)
        assert!(!glob_match("readme.tx?", "readme.tx"), "readme.tx too short");
    }

    #[test]
    fn chm_four_questions_before_copy() {
        // "????copy.exe" — 4 '?' before literal "copy.exe"
        // richcopy.exe has exactly 4 chars ("rich") before "copy" → matches
        assert!(glob_match("????copy.exe", "richcopy.exe"), "richcopy.exe");
        // ricopy.exe has only 3 chars ("ric") before "copy" → does NOT match
        assert!(!glob_match("????copy.exe", "ricopy.exe"), "ricopy.exe too short");
    }

    #[test]
    fn chm_multi_pattern_each_matches() {
        // CHM shows: "readme.txt; readme.doc; richcopy.*"
        // Each pattern is tested individually (the filter layer handles the list).
        assert!(glob_match("readme.txt",  "readme.txt"));
        assert!(glob_match("readme.doc",  "readme.doc"));
        assert!(glob_match("richcopy.*",  "richcopy.exe"));
        assert!(glob_match("richcopy.*",  "richcopy.bak"));
        // A non-matching name fails each pattern
        assert!(!glob_match("readme.txt", "other.txt"));
        assert!(!glob_match("readme.doc", "other.doc"));
        assert!(!glob_match("richcopy.*", "cheapcopy.exe"));
    }

    // ── Directory attribute filter tests ──────────────────────────────────────

    use super::{should_include_dir};
    use videcopy_domain::policy::{FilterPolicy};
    use videcopy_fs_adapter::walk::WalkEntry;
    use std::path::PathBuf;

    fn dir_entry(attrs: u32) -> WalkEntry {
        WalkEntry {
            path: PathBuf::from("somedir"),
            is_dir: true,
            is_symlink: false,
            size: 0,
            modified_secs: 0,
            file_attributes: attrs,
        }
    }

    const ATTR_HIDDEN: u32 = 0x0002;
    const ATTR_SYSTEM: u32 = 0x0004;

    #[test]
    fn dir_include_attr_hidden_matches_hidden_dir() {
        let mut policy = FilterPolicy::default();
        policy.include_dir_attrs.hidden = true;
        // A hidden directory should pass the include-attr filter.
        assert!(should_include_dir(&dir_entry(ATTR_HIDDEN), &policy));
    }

    #[test]
    fn dir_include_attr_hidden_blocks_non_hidden_dir() {
        let mut policy = FilterPolicy::default();
        policy.include_dir_attrs.hidden = true;
        // A non-hidden directory (no attrs) must be excluded.
        assert!(!should_include_dir(&dir_entry(0), &policy));
    }

    #[test]
    fn dir_exclude_attr_system_blocks_system_dir() {
        let mut policy = FilterPolicy::default();
        policy.exclude_dir_attrs.system = true;
        // A system directory must be excluded.
        assert!(!should_include_dir(&dir_entry(ATTR_SYSTEM), &policy));
    }

    #[test]
    fn dir_exclude_attr_system_passes_normal_dir() {
        let mut policy = FilterPolicy::default();
        policy.exclude_dir_attrs.system = true;
        // A normal directory (no attrs) must pass.
        assert!(should_include_dir(&dir_entry(0), &policy));
    }
}
