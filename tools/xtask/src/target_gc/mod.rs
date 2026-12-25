//! 清理 `target/` 及独立 workspace 构建目录里不再使用的旧 hash 产物与历史增量缓存。

mod sweep;
#[cfg(test)]
mod tests;

use crate::support;
use anyhow::{Result, bail};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const USAGE: &str = "target-gc [--dry-run] [--keep <n>] [--keep-bins <n>]";
const DEFAULT_KEEP: usize = 2;
const DEFAULT_KEEP_BINS: usize = 1;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub dry_run: bool,
    pub keep: usize,
    pub keep_bins: usize,
}

impl Options {
    pub(crate) fn parse(args: &[String]) -> Result<Self> {
        let mut dry_run = false;
        let mut keep = DEFAULT_KEEP;
        let mut keep_bins = DEFAULT_KEEP_BINS;
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--dry-run" => dry_run = true,
                "--keep" => {
                    let Some(value) = iter.next() else {
                        bail!("--keep requires a non-negative integer; usage: cargo xtask {USAGE}");
                    };
                    keep = value.parse::<usize>().map_err(|_| {
                        anyhow::anyhow!(
                            "invalid --keep value `{value}`; usage: cargo xtask {USAGE}"
                        )
                    })?;
                }
                "--keep-bins" => {
                    let Some(value) = iter.next() else {
                        bail!(
                            "--keep-bins requires a non-negative integer; usage: cargo xtask {USAGE}"
                        );
                    };
                    keep_bins = value.parse::<usize>().map_err(|_| {
                        anyhow::anyhow!(
                            "invalid --keep-bins value `{value}`; usage: cargo xtask {USAGE}"
                        )
                    })?;
                }
                other => bail!("unknown option `{other}`; usage: cargo xtask {USAGE}"),
            }
        }
        Ok(Self {
            dry_run,
            keep,
            keep_bins,
        })
    }
}

pub fn run(args: Vec<String>) -> Result<()> {
    let options = Options::parse(&args)?;
    let root = support::workspace_root();
    let targets = discover_targets(&root);
    let mut total = sweep::Report::default();

    for target in targets {
        if !target.dir.exists() {
            continue;
        }
        let live_hashes = collect_live_hashes(&root, &target);
        let policy = sweep::Policy {
            keep: options.keep,
            keep_bins: options.keep_bins,
            dry_run: options.dry_run,
        };
        let report = sweep::clean_target(&target.dir, &live_hashes, policy)?;
        let label = target.dir.strip_prefix(&root).unwrap_or(&target.dir);
        let verb = if options.dry_run {
            "would free"
        } else {
            "freed"
        };
        println!(
            "{}: {} {} ({} entries)",
            label.display(),
            verb,
            format_bytes(report.bytes),
            report.entries
        );
        total.bytes += report.bytes;
        total.entries += report.entries;
    }

    let verb = if options.dry_run {
        "would free"
    } else {
        "freed"
    };
    println!(
        "total: {} {} ({} entries)",
        verb,
        format_bytes(total.bytes),
        total.entries
    );
    Ok(())
}

struct TargetScope {
    dir: PathBuf,
    mark_manifest: Option<PathBuf>,
}

fn discover_targets(root: &Path) -> Vec<TargetScope> {
    let main_target = support::target_directory(root).unwrap_or_else(|_| root.join("target"));
    vec![
        TargetScope {
            dir: main_target.clone(),
            mark_manifest: Some(root.join("Cargo.toml")),
        },
        TargetScope {
            dir: main_target.join("loom"),
            mark_manifest: None,
        },
        TargetScope {
            dir: main_target.join("guide-check"),
            mark_manifest: None,
        },
        TargetScope {
            dir: main_target.join("package-consumers"),
            mark_manifest: None,
        },
        TargetScope {
            dir: root.join("fuzz/target"),
            mark_manifest: None,
        },
    ]
}

/// 仅对已有 `debug/deps` 的 workspace 执行 `cargo check --message-format=json`，避免空目录被意外触发编译。
fn collect_live_hashes(root: &Path, target: &TargetScope) -> HashSet<String> {
    let Some(manifest) = &target.mark_manifest else {
        return HashSet::new();
    };
    if !target.dir.join("debug/deps").is_dir() {
        return HashSet::new();
    }
    let output = Command::new("cargo")
        .current_dir(root)
        .env("CARGO_INCREMENTAL", "0")
        .args([
            "check",
            "--locked",
            "--workspace",
            "--all-targets",
            "--message-format=json-render-diagnostics",
            "--manifest-path",
        ])
        .arg(manifest)
        .stderr(Stdio::null())
        .output();
    let Ok(output) = output else {
        return HashSet::new();
    };
    parse_artifact_hashes(&String::from_utf8_lossy(&output.stdout))
}

pub(crate) fn parse_artifact_hashes(stdout: &str) -> HashSet<String> {
    let mut hashes = HashSet::new();
    for line in stdout.lines() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if value["reason"].as_str() != Some("compiler-artifact") {
            continue;
        }
        if let Some(files) = value["filenames"].as_array() {
            for file in files.iter().filter_map(Value::as_str) {
                if let Some((_, hash)) = sweep::split_hex_hash(file) {
                    hashes.insert(hash.to_owned());
                }
            }
        }
        if let Some(exe) = value["executable"].as_str() {
            if let Some((_, hash)) = sweep::split_hex_hash(exe) {
                hashes.insert(hash.to_owned());
            }
        }
    }
    hashes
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
