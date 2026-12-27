//! 清理 `target/` 及独立 workspace 构建目录里不再使用的旧 hash 产物与历史增量缓存。

mod budget;
mod discover;
mod incremental;
mod sweep;
#[cfg(test)]
mod tests;

use crate::support;
use anyhow::{Result, bail};
use discover::{ScopeKind, child_scope_exclusions, collect_live_hashes, discover_targets};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const USAGE: &str =
    "target-gc [--dry-run] [--keep <n>] [--keep-bins <n>] [--max-gib <n>] [--max-bytes <n>]";
const DEFAULT_KEEP: usize = 2;
const DEFAULT_KEEP_BINS: usize = 1;
const GIB: u64 = 1024 * 1024 * 1024;
pub(crate) const DEFAULT_MAX_BYTES: u64 = 40 * GIB;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub dry_run: bool,
    pub keep: usize,
    pub keep_bins: usize,
    pub max_bytes: Option<u64>,
}

impl Options {
    pub(crate) fn parse(args: &[String]) -> Result<Self> {
        let mut dry_run = false;
        let mut keep = DEFAULT_KEEP;
        let mut keep_bins = DEFAULT_KEEP_BINS;
        let mut max_bytes = Some(DEFAULT_MAX_BYTES);
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--dry-run" => dry_run = true,
                "--keep" => keep = parse_usize_arg(&mut iter, "--keep")?,
                "--keep-bins" => keep_bins = parse_usize_arg(&mut iter, "--keep-bins")?,
                "--max-gib" => {
                    let gib = parse_u64_arg(&mut iter, "--max-gib")?;
                    max_bytes = if gib == 0 {
                        None
                    } else {
                        Some(gib.checked_mul(GIB).ok_or_else(|| {
                            anyhow::anyhow!(
                                "--max-gib value `{gib}` overflows u64; usage: cargo xtask {USAGE}"
                            )
                        })?)
                    };
                }
                "--max-bytes" => {
                    let bytes = parse_u64_arg(&mut iter, "--max-bytes")?;
                    max_bytes = (bytes > 0).then_some(bytes);
                }
                other => bail!("unknown option `{other}`; usage: cargo xtask {USAGE}"),
            }
        }
        Ok(Self {
            dry_run,
            keep,
            keep_bins,
            max_bytes,
        })
    }
}

fn parse_usize_arg<'a>(iter: &mut impl Iterator<Item = &'a String>, flag: &str) -> Result<usize> {
    let Some(value) = iter.next() else {
        bail!("{flag} requires a non-negative integer; usage: cargo xtask {USAGE}");
    };
    value
        .parse::<usize>()
        .map_err(|_| anyhow::anyhow!("invalid {flag} value `{value}`; usage: cargo xtask {USAGE}"))
}

fn parse_u64_arg<'a>(iter: &mut impl Iterator<Item = &'a String>, flag: &str) -> Result<u64> {
    let Some(value) = iter.next() else {
        bail!("{flag} requires a non-negative integer; usage: cargo xtask {USAGE}");
    };
    value
        .parse::<u64>()
        .map_err(|_| anyhow::anyhow!("invalid {flag} value `{value}`; usage: cargo xtask {USAGE}"))
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct RunSummary {
    pub before_bytes: u64,
    pub sweep: sweep::Report,
    pub budget: sweep::Report,
}

impl RunSummary {
    pub(crate) fn total_freed_bytes(&self) -> u64 {
        self.sweep.bytes + self.budget.bytes
    }

    pub(crate) fn total_freed_entries(&self) -> usize {
        self.sweep.entries + self.budget.entries
    }

    pub(crate) fn remaining_bytes(&self) -> u64 {
        self.before_bytes.saturating_sub(self.total_freed_bytes())
    }
}

pub fn run(args: Vec<String>) -> Result<()> {
    let options = Options::parse(&args)?;
    let root = support::workspace_root();
    let main_target = support::target_directory(&root).unwrap_or_else(|_| root.join("target"));
    let summary = run_in_root(&root, &main_target, &options, true)?;
    let verb = if options.dry_run {
        "would free"
    } else {
        "freed"
    };
    if let Some(limit) = options.max_bytes {
        println!(
            "budget: {} {} ({} entries; remaining {} / limit {})",
            verb,
            format_bytes(summary.budget.bytes),
            summary.budget.entries,
            format_bytes(summary.remaining_bytes()),
            format_bytes(limit)
        );
    }
    println!(
        "total: {} {} ({} entries; inventory {} -> {})",
        verb,
        format_bytes(summary.total_freed_bytes()),
        summary.total_freed_entries(),
        format_bytes(summary.before_bytes),
        format_bytes(summary.remaining_bytes())
    );
    Ok(())
}

pub(crate) fn run_in_root(
    root: &Path,
    main_target: &Path,
    options: &Options,
    query_live_hashes: bool,
) -> Result<RunSummary> {
    let targets = discover_targets(root, main_target);
    let all_dirs: HashSet<PathBuf> = targets.iter().map(|t| t.dir.clone()).collect();
    let mut summary = RunSummary::default();
    let mut candidates = Vec::new();
    let verb = if options.dry_run {
        "would free"
    } else {
        "freed"
    };

    for target in &targets {
        if !target.dir.exists() {
            continue;
        }
        let excluded = child_scope_exclusions(&target.dir, &all_dirs);
        let scope_before = budget::dir_size(&target.dir, &excluded);
        summary.before_bytes += scope_before;

        let report = match target.kind {
            ScopeKind::WholeDir => {
                if let Some(item) = budget::whole_dir_budget_item(&target.dir) {
                    candidates.push(item);
                }
                sweep::Report::default()
            }
            ScopeKind::Primary | ScopeKind::Auxiliary => {
                let live_hashes = if query_live_hashes {
                    collect_live_hashes(root, target)
                } else {
                    HashSet::new()
                };
                let policy = sweep::Policy {
                    keep: options.keep,
                    keep_bins: options.keep_bins,
                    dry_run: options.dry_run,
                };
                let (report, scope_candidates) = sweep::clean_target(
                    &target.dir,
                    &excluded,
                    &live_hashes,
                    policy,
                    target.kind == ScopeKind::Primary,
                )?;
                candidates.extend(scope_candidates);
                report
            }
        };

        let label = target.dir.strip_prefix(root).unwrap_or(&target.dir);
        println!(
            "{}: {} {} ({} entries; size {})",
            label.display(),
            verb,
            format_bytes(report.bytes),
            report.entries,
            format_bytes(scope_before)
        );
        summary.sweep.bytes += report.bytes;
        summary.sweep.entries += report.entries;
    }

    if let Some(limit) = options.max_bytes {
        let after_sweep = summary.before_bytes.saturating_sub(summary.sweep.bytes);
        summary.budget = budget::enforce_budget(after_sweep, limit, candidates, options.dry_run)?;
    }

    Ok(summary)
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}
