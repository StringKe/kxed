use crate::support;
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};
use tempfile::TempDir;

const GOOD: &str = "fn example() {}\n";
const BAD: &str = "fn example( ){}\n";

struct Repo {
    home: TempDir,
    rustfmt: String,
}

impl Repo {
    fn new() -> Self {
        let formatter = Command::new("sh")
            .args([
                "-c",
                "rustup which rustfmt 2>/dev/null || command -v rustfmt",
            ])
            .output()
            .unwrap();
        assert!(formatter.status.success(), "找不到 rustfmt");
        let repo = Self {
            home: tempfile::tempdir().unwrap(),
            rustfmt: String::from_utf8(formatter.stdout).unwrap(),
        };
        fs::create_dir(repo.work()).unwrap();
        fs::write(repo.home.path().join("calls"), "").unwrap();
        for (name, script) in [
            ("rustup", "echo \"$HOME/$2\""),
            ("rustfmt", "exec \"$REAL_RUSTFMT\" \"$@\""),
            ("cargo", "exit 1"),
        ] {
            let file = repo.home.path().join(name);
            let content = format!("#!/bin/sh\necho {name} >> \"$HOME/calls\"\n{script}\n");
            fs::write(&file, content).unwrap();
            fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        repo.git(&["init", "--quiet", "-b", "main"]);
        repo
    }

    fn work(&self) -> PathBuf {
        self.home.path().join("work")
    }

    fn write(&self, file: &str, content: &str) {
        let path = self.work().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn run(&self, args: &[&str]) -> Output {
        let home = self.home.path();
        let hooks = support::workspace_root().join(".githooks");
        let path = support::toolchain::path_with_bin_first(home, env::var_os("PATH").as_deref());
        Command::new("git")
            .current_dir(self.work())
            .env_clear()
            .env("HOME", home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("REAL_RUSTFMT", self.rustfmt.trim())
            .env("PATH", path.unwrap())
            .args([
                "-c",
                "user.name=xtask",
                "-c",
                "user.email=xtask@example.invalid",
            ])
            .args(["-c", "commit.gpgSign=false", "-c"])
            .arg(format!("core.hooksPath={}", hooks.display()))
            .args(args)
            .output()
            .unwrap()
    }

    fn git(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    fn commit(&self, success: bool) {
        let before = self.calls();
        let output = self.run(&["commit", "--quiet", "-m", "test"]);
        assert_eq!(output.status.success(), success, "{output:?}");
        if !success {
            assert!(
                self.calls()[before.len()..]
                    .lines()
                    .any(|tool| tool == "rustfmt"),
                "{output:?}"
            );
        }
    }

    fn calls(&self) -> String {
        fs::read_to_string(self.home.path().join("calls")).unwrap()
    }
}

#[test]
fn checks_only_the_index_and_allows_retry_after_restaging() {
    let repo = Repo::new();
    let file = "src/two words\n三.rs";
    repo.write(file, BAD);
    repo.git(&["add", "--", file]);
    repo.write(file, GOOD);
    repo.commit(false);
    assert_eq!(repo.git(&["show", &format!(":{file}")]), BAD);
    assert_eq!(fs::read_to_string(repo.work().join(file)).unwrap(), GOOD);

    repo.git(&["add", "--", file]);
    repo.write(file, BAD);
    repo.commit(true);
    assert_eq!(repo.git(&["show", &format!("HEAD:{file}")]), GOOD);
    assert_eq!(fs::read_to_string(repo.work().join(file)).unwrap(), BAD);
}

#[test]
fn documentation_and_vendored_changes_skip_rust_tools() {
    let repo = Repo::new();
    repo.write("README.md", "docs");
    repo.git(&["add", "."]);
    repo.commit(true);
    repo.write("third_party/example/src/lib.rs", BAD);
    repo.git(&["add", "."]);
    repo.commit(true);
    assert_eq!(repo.calls(), "");
}

#[test]
fn checkout_filters_cannot_hide_a_bad_index_blob() {
    let repo = Repo::new();
    repo.write("src/lib.rs", BAD);
    repo.git(&["add", "src/lib.rs"]);
    repo.git(&[
        "config",
        "filter.review.smudge",
        "sed 's/example( ){}/example() {}/'",
    ]);
    repo.write(".gitattributes", "*.rs filter=review\n");
    assert_eq!(repo.git(&["cat-file", "--filters", ":src/lib.rs"]), GOOD);
    repo.commit(false);
    assert_eq!(repo.git(&["show", ":src/lib.rs"]), BAD);
}

#[test]
fn sparse_manifest_and_literal_nul_do_not_hide_the_next_file() {
    let repo = Repo::new();
    repo.write("other/Cargo.toml", "[package]\nedition = \"2024\"\n");
    repo.git(&["add", "other/Cargo.toml"]);
    repo.commit(true);
    repo.git(&["update-index", "--skip-worktree", "other/Cargo.toml"]);
    fs::remove_file(repo.work().join("other/Cargo.toml")).unwrap();
    repo.write("a.rs", "fn f() {\n    let _ = \"中\0文\";\n}\n");
    repo.write("b.rs", BAD);
    repo.git(&["add", "a.rs", "b.rs"]);
    repo.commit(false);
    repo.write("b.rs", GOOD);
    repo.git(&["add", "b.rs"]);
    repo.commit(true);
}

#[test]
fn path_limited_commit_uses_the_index_prepared_by_git() {
    let repo = Repo::new();
    repo.write("one.rs", GOOD);
    repo.write("two.rs", GOOD);
    repo.git(&["add", "."]);
    repo.commit(true);

    repo.write("two.rs", BAD);
    repo.git(&["add", "two.rs"]);
    repo.write("one.rs", "pub fn updated() {}\n");
    repo.git(&["commit", "--quiet", "--only", "-m", "one", "--", "one.rs"]);
    assert_eq!(repo.git(&["show", "HEAD:one.rs"]), "pub fn updated() {}\n");
    assert_eq!(repo.git(&["show", "HEAD:two.rs"]), GOOD);
    assert_eq!(repo.git(&["show", ":two.rs"]), BAD);
    repo.commit(false);
}

#[test]
fn deleting_rust_skips_the_formatter_but_renaming_to_rust_checks_it() {
    let repo = Repo::new();
    repo.write("old.rs", GOOD);
    repo.write("new.txt", BAD);
    repo.git(&["add", "."]);
    repo.commit(true);
    let calls = repo.calls();
    repo.git(&["rm", "old.rs"]);
    repo.commit(true);
    assert_eq!(repo.calls(), calls);
    repo.git(&["mv", "new.txt", "new.rs"]);
    repo.commit(false);
}

#[test]
fn nearest_staged_manifest_selects_the_edition_for_each_crate() {
    let repo = Repo::new();
    let older = "[package]\nedition = \"2021\"\n";
    repo.write("Cargo.toml", older);
    repo.write("src/lib.rs", "fn gen() {}\n");
    repo.write("nested/Cargo.toml", "[package]\nedition = \"2024\"\n");
    repo.write("nested/src/lib.rs", "fn gen() {}\n");
    repo.git(&["add", "."]);
    repo.write("nested/Cargo.toml", older);
    repo.commit(false);

    repo.write("nested/src/lib.rs", "fn r#gen() {}\n");
    repo.git(&["add", "nested/src/lib.rs"]);
    repo.commit(true);
}

#[test]
fn batches_same_edition_without_visiting_unstaged_modules() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "mod child;\n");
    for i in 1..64 {
        repo.write(&format!("src/item_{i}.rs"), GOOD);
    }
    repo.git(&["add", "."]);
    repo.write("src/child.rs", BAD);
    repo.commit(true);
    let calls = repo.calls();
    let count = calls.lines().filter(|line| *line == "rustfmt").count();
    assert!((1..=3).contains(&count), "{calls}");
}
