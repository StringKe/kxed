use super::sweep;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScopeKind {
    Primary,
    Auxiliary,
    WholeDir,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct TargetScope {
    pub dir: PathBuf,
    pub mark_manifest: Option<PathBuf>,
    pub kind: ScopeKind,
}

pub(crate) fn discover_targets(root: &Path, main_target: &Path) -> Vec<TargetScope> {
    let mut scopes = vec![
        TargetScope {
            dir: main_target.to_path_buf(),
            mark_manifest: Some(root.join("Cargo.toml")),
            kind: ScopeKind::Primary,
        },
        aux_scope(main_target.join("loom")),
        aux_scope(main_target.join("guide-check")),
        aux_scope(main_target.join("package-consumers")),
        aux_scope(main_target.join("push-check")),
        aux_scope(main_target.join("clippy-backends")),
        aux_scope(main_target.join("tests")),
        TargetScope {
            dir: main_target.join("doc"),
            mark_manifest: None,
            kind: ScopeKind::WholeDir,
        },
        aux_scope(root.join("fuzz/target")),
        aux_scope(root.join("desktop/target")),
    ];

    for worktree_target in discover_worktree_targets(root) {
        scopes.push(aux_scope(worktree_target));
    }

    let mut seen = HashSet::new();
    scopes.retain(|scope| seen.insert(scope.dir.clone()));
    scopes
}

pub(crate) fn child_scope_exclusions(
    scope_dir: &Path,
    all_dirs: &HashSet<PathBuf>,
) -> HashSet<PathBuf> {
    all_dirs
        .iter()
        .filter(|other| other.as_path() != scope_dir && other.starts_with(scope_dir))
        .cloned()
        .collect()
}

fn aux_scope(dir: PathBuf) -> TargetScope {
    TargetScope {
        dir,
        mark_manifest: None,
        kind: ScopeKind::Auxiliary,
    }
}

fn discover_worktree_targets(root: &Path) -> Vec<PathBuf> {
    let worktrees_dir = root.join(".claude/worktrees");
    let Ok(entries) = fs::read_dir(worktrees_dir) else {
        return Vec::new();
    };
    let mut targets = Vec::new();
    for entry in entries.flatten() {
        let candidate = entry.path().join("target");
        if candidate.is_dir() {
            targets.push(candidate);
        }
    }
    targets.sort();
    targets
}

/// 仅对已有 `debug/deps` 的 workspace 执行 `cargo check --message-format=json`，避免空目录被意外触发编译。
pub(crate) fn collect_live_hashes(root: &Path, target: &TargetScope) -> HashSet<String> {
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
        if let Some(exe) = value["executable"].as_str()
            && let Some((_, hash)) = sweep::split_hex_hash(exe)
        {
            hashes.insert(hash.to_owned());
        }
    }
    hashes
}
