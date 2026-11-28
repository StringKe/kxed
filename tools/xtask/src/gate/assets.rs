use crate::support;
use anyhow::{ensure, Result};
use std::path::Path;
use std::process::Command;

const BROWSER_ASSETS: &str = "plugins/livecell/engine/assets";

pub fn browser_assets_clean() -> Result<()> {
    assets_clean(&support::workspace_root(), BROWSER_ASSETS)
}

/// `git diff` 只比较已跟踪文件；bundle 多产出而未提交的文件只会以未跟踪状态出现。
pub(super) fn assets_clean(repo: &Path, path: &str) -> Result<()> {
    let output = support::output(Command::new("git").current_dir(repo).args([
        "status",
        "--porcelain",
        "--untracked-files=all",
        "--",
        path,
    ]))?;
    let changes = String::from_utf8_lossy(&output.stdout);
    ensure!(
        changes.trim().is_empty(),
        "{path} differs from the committed bundle:\n{changes}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::assets_clean;
    use std::path::Path;
    use std::process::Command;

    fn git(repo: &Path, args: &[&str]) {
        let status = Command::new("git")
            .current_dir(repo)
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?} returned {status}");
    }

    fn repository() -> tempfile::TempDir {
        let repo = tempfile::tempdir().unwrap();
        let path = repo.path();
        git(path, &["init", "--quiet"]);
        std::fs::create_dir(path.join("assets")).unwrap();
        std::fs::write(path.join("assets/runtime.js"), "bundle").unwrap();
        git(path, &["add", "assets/runtime.js"]);
        git(
            path,
            &[
                "-c",
                "user.name=xtask",
                "-c",
                "user.email=xtask@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--quiet",
                "-m",
                "bundle",
            ],
        );
        repo
    }

    #[test]
    fn committed_assets_are_clean() {
        let repo = repository();
        assets_clean(repo.path(), "assets").unwrap();
    }

    #[test]
    fn a_modified_bundle_is_rejected() {
        let repo = repository();
        std::fs::write(repo.path().join("assets/runtime.js"), "rebuilt").unwrap();
        assert!(assets_clean(repo.path(), "assets").is_err());
    }

    #[test]
    fn an_uncommitted_new_bundle_file_is_rejected() {
        let repo = repository();
        std::fs::write(repo.path().join("assets/chunk-a1b2.js"), "chunk").unwrap();
        assert!(assets_clean(repo.path(), "assets").is_err());
    }
}
