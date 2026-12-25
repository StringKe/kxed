use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn command(program: &str, dir: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.current_dir(dir);
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(key);
        }
    }
    cmd
}

fn checkout(dir: &Path, hooks: &str, separate_git_dir: bool) {
    fs::create_dir_all(dir.join("tools/xtask")).unwrap();
    fs::write(dir.join("Cargo.toml"), "[workspace]\n").unwrap();
    fs::write(dir.join("tools/xtask/Cargo.toml"), "[package]\n").unwrap();
    let mut init = command("git", dir);
    init.args(["init", "--quiet"]);
    if separate_git_dir {
        init.arg("--separate-git-dir").arg(dir.join("metadata"));
    }
    assert!(init.status().unwrap().success());
    assert!(
        command("git", dir)
            .args(["config", "--local", "core.hooksPath", hooks])
            .status()
            .unwrap()
            .success()
    );
}

fn status(dir: &Path) -> Output {
    command(env!("CARGO_BIN_EXE_xtask"), dir)
        .args(["hooks", "status"])
        .output()
        .unwrap()
}

#[test]
fn xtask_checks_the_calling_checkout_and_stops_at_git_boundaries() {
    let parent = tempfile::tempdir().unwrap();
    let nested = parent.path().join("nested");
    checkout(parent.path(), ".githooks", false);
    checkout(&nested, ".other-hooks", true);
    let outer = status(parent.path());
    assert!(outer.status.success(), "{outer:?}");
    let inside = nested.join("tools/xtask");
    let inner = status(&inside);
    assert!(!inner.status.success(), "{inner:?}");
    assert!(String::from_utf8_lossy(&inner.stderr).contains(".other-hooks"));
    fs::remove_file(inside.join("Cargo.toml")).unwrap();
    let missing = status(&inside);
    assert!(!missing.status.success(), "{missing:?}");
    assert!(String::from_utf8_lossy(&missing.stderr).contains("找不到 kxed 工作区"));
}
