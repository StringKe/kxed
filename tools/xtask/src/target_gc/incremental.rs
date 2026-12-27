use super::budget::{BudgetItem, entry_mtime, remove_entry};
use super::sweep::Report;
use anyhow::Result;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const ORPHAN_UNIT_GROUP: &str = "";

pub(crate) fn is_incremental_dir_name(name: &str) -> bool {
    name == "incremental" || name.starts_with("incremental.")
}

pub(crate) fn clean_profile_incremental_dirs(
    profile_dir: &Path,
    keep: usize,
    dry_run: bool,
    budget_priority: u8,
    report: &mut Report,
    candidates: &mut Vec<BudgetItem>,
) -> Result<()> {
    let Ok(entries) = fs::read_dir(profile_dir) else {
        return Ok(());
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(is_incremental_dir_name)
        })
        .collect();
    dirs.sort();
    for dir in dirs {
        clean_incremental_dir(&dir, keep, dry_run, budget_priority, report, candidates)?;
    }
    Ok(())
}

pub(crate) fn clean_incremental_dir(
    dir: &Path,
    keep: usize,
    dry_run: bool,
    budget_priority: u8,
    report: &mut Report,
    candidates: &mut Vec<BudgetItem>,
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
        if let Some((crate_name, _)) = split_incremental_name(name) {
            let mtime = entry_mtime(&path);
            by_crate
                .entry(crate_name.to_owned())
                .or_default()
                .push((mtime, path));
            continue;
        }
        collect_nested_incremental_units(&path, &mut by_crate);
    }

    for (_, mut generations) in by_crate {
        generations.sort_by_key(|entry| std::cmp::Reverse(entry.0));
        for (idx, (mtime, path)) in generations.into_iter().enumerate() {
            if idx < keep {
                candidates.push(BudgetItem {
                    priority: budget_priority,
                    mtime,
                    paths: vec![path],
                });
            } else {
                remove_entry(&path, dry_run, report)?;
            }
        }
    }
    Ok(())
}

fn collect_nested_incremental_units(
    container: &Path,
    by_crate: &mut HashMap<String, Vec<(SystemTime, PathBuf)>>,
) {
    let Ok(entries) = fs::read_dir(container) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if let Some((crate_name, _)) = split_incremental_name(name) {
            let mtime = entry_mtime(&path);
            by_crate
                .entry(crate_name.to_owned())
                .or_default()
                .push((mtime, path));
            continue;
        }
        if is_kache_unit_key(name) {
            let crate_name =
                kache_unit_crate_name(&path).unwrap_or_else(|| ORPHAN_UNIT_GROUP.into());
            let mtime = kache_unit_mtime(&path);
            by_crate.entry(crate_name).or_default().push((mtime, path));
        }
    }
}

fn is_kache_unit_key(name: &str) -> bool {
    name.len() >= 16 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

fn kache_unit_crate_name(unit_dir: &Path) -> Option<String> {
    let rustc_dir = unit_dir.join("rustc");
    let entries = fs::read_dir(rustc_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if let Some(name) = path.file_name().and_then(|n| n.to_str())
            && let Some((crate_name, _)) = split_incremental_name(name)
        {
            return Some(crate_name.to_owned());
        }
    }
    None
}

fn kache_unit_mtime(unit_dir: &Path) -> SystemTime {
    let mut latest = entry_mtime(unit_dir);
    let rustc_dir = unit_dir.join("rustc");
    if rustc_dir.is_dir() {
        let rustc_latest = entry_mtime(&rustc_dir);
        if rustc_latest > latest {
            latest = rustc_latest;
        }
    }
    latest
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
