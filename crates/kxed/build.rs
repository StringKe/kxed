use std::path::{Path, PathBuf};
use std::process::Command;

const UNKNOWN_REVISION: &str = "unknown";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));

    let revision =
        detect_framework_revision(&manifest_dir).unwrap_or_else(|| UNKNOWN_REVISION.to_owned());
    println!("cargo:rustc-env=KXED_FRAMEWORK_REVISION={revision}");
}

fn detect_framework_revision(dir: &Path) -> Option<String> {
    let sha = git_output(dir, &["rev-parse", "--short=12", "HEAD"])?;
    if sha.is_empty() {
        return None;
    }

    register_git_rerun_paths(dir);

    let dirty = git_output(dir, &["status", "--porcelain", "--untracked-files=no"])
        .is_some_and(|status| !status.is_empty());

    if dirty {
        Some(format!("{sha}-dirty"))
    } else {
        Some(sha)
    }
}

fn register_git_rerun_paths(dir: &Path) {
    emit_git_path(dir, "HEAD");
    emit_git_path(dir, "index");
    if let Some(symbolic_ref) = git_output(dir, &["rev-parse", "--symbolic-full-name", "HEAD"]) {
        if !symbolic_ref.is_empty() && symbolic_ref != "HEAD" {
            emit_git_path(dir, &symbolic_ref);
        }
    }
    emit_git_path(dir, "packed-refs");
    // 监听包内与工作区全部路径依赖源码目录及清单，确保修改任意已跟踪源码（含 third_party）后无需刷新 index 即重算 -dirty。
    for rel in ["Cargo.toml", "src"] {
        let candidate = dir.join(rel);
        if candidate.exists() {
            println!("cargo:rerun-if-changed={}", candidate.display());
        }
    }
    if let Some(toplevel) = git_output(dir, &["rev-parse", "--show-toplevel"]) {
        let root = Path::new(&toplevel);
        for rel in ["Cargo.toml", "Cargo.lock", "crates", "third_party"] {
            let candidate = root.join(rel);
            if candidate.exists() {
                println!("cargo:rerun-if-changed={}", candidate.display());
            }
        }
    }
}

fn emit_git_path(dir: &Path, git_rel: &str) {
    let Some(path_str) = git_output(dir, &["rev-parse", "--git-path", git_rel]) else {
        return;
    };
    if path_str.is_empty() {
        return;
    }
    let candidate = Path::new(&path_str);
    let resolved = if candidate.is_relative() {
        dir.join(candidate)
    } else {
        candidate.to_path_buf()
    };
    if resolved.exists() {
        println!("cargo:rerun-if-changed={}", resolved.display());
    }
}

fn git_output(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .arg("--no-optional-locks")
        .args(args)
        .current_dir(dir)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout)
        .ok()
        .map(|s| s.trim().to_owned())
}
