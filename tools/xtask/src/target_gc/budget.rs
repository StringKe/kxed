use super::sweep::Report;
use anyhow::{Context, Result};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub(crate) const PRIORITY_WHOLE_DIR: u8 = 0;
pub(crate) const PRIORITY_AUX_SCOPE: u8 = 1;
pub(crate) const PRIORITY_PRIMARY_INC: u8 = 2;
pub(crate) const PRIORITY_PRIMARY_HEX: u8 = 3;

#[derive(Debug, Clone)]
pub(crate) struct BudgetItem {
    pub priority: u8,
    pub mtime: SystemTime,
    pub paths: Vec<PathBuf>,
}

pub(crate) fn whole_dir_budget_item(dir: &Path) -> Option<BudgetItem> {
    if !dir.is_dir() {
        return None;
    }
    Some(BudgetItem {
        priority: PRIORITY_WHOLE_DIR,
        mtime: entry_mtime(dir),
        paths: vec![dir.to_path_buf()],
    })
}

pub(crate) fn enforce_budget(
    mut current_bytes: u64,
    max_bytes: u64,
    mut candidates: Vec<BudgetItem>,
    dry_run: bool,
) -> Result<Report> {
    let mut report = Report::default();
    if current_bytes <= max_bytes {
        return Ok(report);
    }
    candidates.sort_by_key(|item| (item.priority, item.mtime));
    for item in candidates {
        if current_bytes <= max_bytes {
            break;
        }
        let mut item_report = Report::default();
        for path in &item.paths {
            remove_entry(path, dry_run, &mut item_report)?;
        }
        current_bytes = current_bytes.saturating_sub(item_report.bytes);
        report.bytes += item_report.bytes;
        report.entries += item_report.entries;
    }
    Ok(report)
}

pub(crate) fn dir_size(path: &Path, excluded_roots: &HashSet<PathBuf>) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    let mut total = 0;
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let child = entry.path();
            if excluded_roots.contains(&child) {
                continue;
            }
            total += dir_size(&child, excluded_roots);
        }
    }
    total
}

pub(crate) fn entry_mtime(path: &Path) -> SystemTime {
    let mut latest = fs::metadata(path)
        .and_then(|meta| meta.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH);
    if path.is_dir()
        && let Ok(entries) = fs::read_dir(path)
    {
        for entry in entries.flatten() {
            if let Ok(modified) = entry.metadata().and_then(|meta| meta.modified())
                && modified > latest
            {
                latest = modified;
            }
        }
    }
    latest
}

pub(crate) fn remove_entry(path: &Path, dry_run: bool, report: &mut Report) -> Result<()> {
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
