use anyhow::{Context, Result};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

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
    live_hashes: &HashSet<String>,
    policy: Policy,
) -> Result<Report> {
    let mut report = Report::default();
    for profile_dir in discover_profile_dirs(target_dir)? {
        clean_hex_dir(
            &profile_dir.join("deps"),
            live_hashes,
            policy,
            true,
            &mut report,
        )?;
        clean_hex_dir(
            &profile_dir.join("examples"),
            live_hashes,
            policy,
            true,
            &mut report,
        )?;
        clean_hex_dir(
            &profile_dir.join("build"),
            live_hashes,
            policy,
            false,
            &mut report,
        )?;
        clean_hex_dir(
            &profile_dir.join(".fingerprint"),
            live_hashes,
            policy,
            false,
            &mut report,
        )?;
        clean_incremental_dir(
            &profile_dir.join("incremental"),
            policy.keep,
            policy.dry_run,
            &mut report,
        )?;
    }
    Ok(report)
}

fn discover_profile_dirs(target_dir: &Path) -> Result<Vec<PathBuf>> {
    let mut profiles = Vec::new();
    let Ok(entries) = fs::read_dir(target_dir) else {
        return Ok(profiles);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if is_profile_dir(&path) {
            profiles.push(path);
            continue;
        }
        let Ok(nested) = fs::read_dir(&path) else {
            continue;
        };
        for child in nested.flatten() {
            let child_path = child.path();
            if child_path.is_dir() && is_profile_dir(&child_path) {
                profiles.push(child_path);
            }
        }
    }
    Ok(profiles)
}

fn is_profile_dir(dir: &Path) -> bool {
    dir.join("deps").is_dir()
        || dir.join("incremental").is_dir()
        || dir.join(".fingerprint").is_dir()
}

fn clean_hex_dir(
    dir: &Path,
    live_hashes: &HashSet<String>,
    policy: Policy,
    apply_bin_limit: bool,
    report: &mut Report,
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
        for (_, paths) in stale.into_iter().skip(limit) {
            for path in paths {
                remove_entry(&path, policy.dry_run, report)?;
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

fn clean_incremental_dir(
    dir: &Path,
    keep: usize,
    dry_run: bool,
    report: &mut Report,
) -> Result<()> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(());
    };
    let mut by_crate: HashMap<String, Vec<(SystemTime, PathBuf)>> = HashMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some((crate_name, _)) = split_incremental_name(name) else {
            continue;
        };
        let mtime = entry_mtime(&path);
        by_crate
            .entry(crate_name.to_owned())
            .or_default()
            .push((mtime, path));
    }

    for (_, mut generations) in by_crate {
        generations.sort_by_key(|entry| std::cmp::Reverse(entry.0));
        for (_, path) in generations.into_iter().skip(keep) {
            remove_entry(&path, dry_run, report)?;
        }
    }
    Ok(())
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

/// `incremental/` 目录命名为 `<crate>-<base36_svh>`，后缀至少 10 位小写字母数字。
pub(crate) fn split_incremental_name(name: &str) -> Option<(&str, &str)> {
    let (stem, svh) = name.rsplit_once('-')?;
    if stem.is_empty()
        || svh.len() < 10
        || !svh
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    {
        return None;
    }
    Some((stem, svh))
}

fn max_mtime(paths: &[PathBuf]) -> SystemTime {
    paths
        .iter()
        .map(|p| entry_mtime(p))
        .max()
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

fn entry_mtime(path: &Path) -> SystemTime {
    let mut latest = fs::metadata(path)
        .and_then(|meta| meta.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH);
    if path.is_dir() {
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                if let Ok(modified) = entry.metadata().and_then(|meta| meta.modified()) {
                    if modified > latest {
                        latest = modified;
                    }
                }
            }
        }
    }
    latest
}

fn remove_entry(path: &Path, dry_run: bool, report: &mut Report) -> Result<()> {
    let bytes = entry_size(path);
    if !dry_run {
        if path.is_dir() {
            fs::remove_dir_all(path)
                .with_context(|| format!("could not remove directory {}", path.display()))?;
        } else if path.exists() {
            fs::remove_file(path)
                .with_context(|| format!("could not remove file {}", path.display()))?;
        }
    }
    report.bytes += bytes;
    report.entries += 1;
    Ok(())
}

fn entry_size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    let mut total = 0;
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            total += entry_size(&entry.path());
        }
    }
    total
}
