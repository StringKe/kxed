use super::budget::{
    BudgetItem, PRIORITY_AUX_SCOPE, PRIORITY_PRIMARY_HEX, PRIORITY_PRIMARY_INC, entry_mtime,
    remove_entry,
};
use super::incremental::{clean_profile_incremental_dirs, is_incremental_dir_name};
use anyhow::Result;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MAX_PROFILE_DEPTH: usize = 4;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Report {
    pub bytes: u64,
    pub entries: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Policy {
    pub keep: usize,
    pub keep_bins: usize,
    pub dry_run: bool,
}

pub(crate) fn clean_target(
    target_dir: &Path,
    excluded_roots: &HashSet<PathBuf>,
    live_hashes: &HashSet<String>,
    policy: Policy,
    is_primary: bool,
) -> Result<(Report, Vec<BudgetItem>)> {
    let mut report = Report::default();
    let mut candidates = Vec::new();
    let hex_priority = if is_primary {
        PRIORITY_PRIMARY_HEX
    } else {
        PRIORITY_AUX_SCOPE
    };
    let inc_priority = if is_primary {
        PRIORITY_PRIMARY_INC
    } else {
        PRIORITY_AUX_SCOPE
    };

    for profile_dir in discover_profile_dirs(target_dir, excluded_roots)? {
        clean_hex_dir(
            &profile_dir.join("deps"),
            live_hashes,
            policy,
            true,
            hex_priority,
            &mut report,
            &mut candidates,
        )?;
        clean_hex_dir(
            &profile_dir.join("examples"),
            live_hashes,
            policy,
            true,
            hex_priority,
            &mut report,
            &mut candidates,
        )?;
        clean_hex_dir(
            &profile_dir.join("build"),
            live_hashes,
            policy,
            false,
            hex_priority,
            &mut report,
            &mut candidates,
        )?;
        clean_hex_dir(
            &profile_dir.join(".fingerprint"),
            live_hashes,
            policy,
            false,
            hex_priority,
            &mut report,
            &mut candidates,
        )?;
        clean_profile_incremental_dirs(
            &profile_dir,
            policy.keep,
            policy.dry_run,
            inc_priority,
            &mut report,
            &mut candidates,
        )?;
    }
    Ok((report, candidates))
}

fn discover_profile_dirs(
    target_dir: &Path,
    excluded_roots: &HashSet<PathBuf>,
) -> Result<Vec<PathBuf>> {
    let mut profiles = Vec::new();
    collect_profile_dirs(target_dir, excluded_roots, 0, &mut profiles);
    profiles.sort();
    Ok(profiles)
}

fn collect_profile_dirs(
    dir: &Path,
    excluded_roots: &HashSet<PathBuf>,
    depth: usize,
    profiles: &mut Vec<PathBuf>,
) {
    if depth >= MAX_PROFILE_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() || excluded_roots.contains(&path) {
            continue;
        }
        if is_profile_dir(&path) {
            profiles.push(path);
            continue;
        }
        collect_profile_dirs(&path, excluded_roots, depth + 1, profiles);
    }
}

fn is_profile_dir(dir: &Path) -> bool {
    if dir.join("deps").is_dir() || dir.join(".fingerprint").is_dir() {
        return true;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        path.is_dir()
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(is_incremental_dir_name)
    })
}

fn clean_hex_dir(
    dir: &Path,
    live_hashes: &HashSet<String>,
    policy: Policy,
    apply_bin_limit: bool,
    budget_priority: u8,
    report: &mut Report,
    candidates: &mut Vec<BudgetItem>,
) -> Result<()> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(());
    };
    let mut by_stem: HashMap<String, HashMap<String, Vec<PathBuf>>> = HashMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if apply_bin_limit && is_temp_stream_artifact(name) {
            remove_entry(&path, policy.dry_run, report)?;
            continue;
        }
        let Some((stem, hash)) = split_hex_hash(name) else {
            continue;
        };
        by_stem
            .entry(stem.to_owned())
            .or_default()
            .entry(hash.to_owned())
            .or_default()
            .push(path);
    }

    for (stem, generations) in by_stem {
        let mut stale: Vec<(SystemTime, Vec<PathBuf>)> = Vec::new();
        let mut is_exec_stem = false;
        for (hash, paths) in generations {
            if apply_bin_limit && !stem.starts_with("lib") && has_executable_artifact(&paths) {
                is_exec_stem = true;
            }
            if live_hashes.contains(&hash) {
                continue;
            }
            let mtime = max_mtime(&paths);
            stale.push((mtime, paths));
        }
        let limit = if is_exec_stem {
            policy.keep_bins
        } else {
            policy.keep
        };
        stale.sort_by_key(|entry| std::cmp::Reverse(entry.0));
        for (idx, (mtime, paths)) in stale.into_iter().enumerate() {
            if idx < limit {
                candidates.push(BudgetItem {
                    priority: budget_priority,
                    mtime,
                    paths,
                });
            } else {
                for path in paths {
                    remove_entry(&path, policy.dry_run, report)?;
                }
            }
        }
    }
    Ok(())
}

fn is_temp_stream_artifact(name: &str) -> bool {
    name.contains(".temp-stream-")
}

fn has_executable_artifact(paths: &[PathBuf]) -> bool {
    paths.iter().any(|path| {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        !name.contains('.') || name.ends_with(".exe")
    })
}

/// 从文件路径或文件名提取 `(<stem>, <16位hex>)`，兼容 `.rlib`、`.rmeta`、`.rcgu.o`、`.dSYM` 与无后缀可执行文件。
pub(crate) fn split_hex_hash(path_or_name: &str) -> Option<(&str, &str)> {
    let name = Path::new(path_or_name).file_name()?.to_str()?;
    let base = strip_known_suffixes(name);
    let (stem, hash) = base.rsplit_once('-')?;
    if stem.is_empty() || hash.len() != 16 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some((stem, hash))
}

fn strip_known_suffixes(mut name: &str) -> &str {
    if name.ends_with(".rcgu.o") {
        return name.split('.').next().unwrap_or(name);
    }
    for suffix in [
        ".dSYM", ".rlib", ".rmeta", ".dylib", ".so", ".dll", ".exe", ".pdb", ".dwp", ".d", ".o",
        ".a",
    ] {
        if let Some(stripped) = name.strip_suffix(suffix) {
            name = stripped;
            break;
        }
    }
    if let Some(stripped) = name.strip_suffix(".rcgu") {
        name = stripped;
    }
    name
}

fn max_mtime(paths: &[PathBuf]) -> SystemTime {
    paths
        .iter()
        .map(|p| entry_mtime(p))
        .max()
        .unwrap_or(SystemTime::UNIX_EPOCH)
}
