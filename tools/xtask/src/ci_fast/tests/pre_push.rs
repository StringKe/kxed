use crate::support;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use tempfile::TempDir;

const DOCS: &str = "xtask docs-check --strict-prose";
const CHECK: &str = "check --locked --all-features --manifest-path";
const ALL: &str = "check --locked --all-features --all-targets --manifest-path";

struct Repo(TempDir);

impl Repo {
    fn new() -> Self {
        let repo = Self(tempfile::tempdir().unwrap());
        fs::create_dir_all(repo.work().join("docs/design")).unwrap();
        for (name, script) in [
            (
                "rustup",
                r#"#!/bin/sh
if [ "$1" = run ]; then
  test -z "$CARGO_TARGET_DIR" || exit 94
  echo "$*" >> "$HOME/calls"
else
  echo "$HOME/$2"
fi
"#,
            ),
            (
                "rustfmt",
                r#"#!/bin/sh
for file in "$@"; do
  case "$file" in *.rs) echo "fmt ${file#*/tree/}" >> "$HOME/calls" ;; esac
done
test ! -e "$HOME/fmt-fail"
"#,
            ),
            (
                "cargo",
                r#"#!/bin/sh
test -z "$GIT_DIR$GIT_INDEX_FILE$GIT_WORK_TREE$GIT_CONFIG_PARAMETERS" || exit 98
echo "$*" >> "$HOME/calls"
if [ "$1 $2" = "xtask docs-check" ]; then
  test "$CARGO_TARGET_DIR" = "$HOME/cache/docs-check" || exit 97
else
  test "$CARGO_TARGET_DIR" = "$HOME/cache/push-check" || exit 96
fi
test ! -e "$HOME/fail"
"#,
            ),
        ] {
            let file = repo.0.path().join(name);
            fs::write(&file, script).unwrap();
            fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        repo.git(&["init", "--quiet", "-b", "main"]);
        repo.git(&["config", "user.name", "xtask"]);
        repo.git(&["config", "user.email", "xtask@example.invalid"]);
        repo
    }

    fn work(&self) -> PathBuf {
        self.0.path().join("work")
    }

    fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let home = self.0.path();
        let path = env::var_os("PATH").unwrap();
        let dirs = std::iter::once(home.to_path_buf()).chain(env::split_paths(&path));
        let mut cmd = Command::new(program);
        cmd.current_dir(self.work())
            .env_clear()
            .env("HOME", home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("CARGO_TARGET_DIR", home.join("cache"))
            .env("PATH", env::join_paths(dirs).unwrap());
        cmd
    }

    fn git(&self, args: &[&str]) -> String {
        let output = self.command("git").args(args).output().unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn commit(&self, path: &str, content: &str) -> String {
        fs::create_dir_all(self.work().join(path).parent().unwrap()).unwrap();
        fs::write(self.work().join(path), content).unwrap();
        self.git(&["add", "-A"]);
        self.git(&["commit", "--quiet", "-m", "test"]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn assert_calls(&self, expected: &str) {
        let calls = self.0.path().join("calls");
        assert_eq!(
            fs::read_to_string(&calls).unwrap_or_default().trim(),
            expected
        );
        fs::write(calls, "").unwrap();
    }

    fn check(&self, input: &str, expected: &str) {
        self.expect(input, true, expected);
    }

    fn expect(&self, input: &str, success: bool, expected: &str) {
        self.expect_remote("origin", input, success, expected);
    }

    fn expect_remote(&self, remote: &str, input: &str, success: bool, expected: &str) {
        let mut hook = self
            .command(support::workspace_root().join(".githooks/pre-push"))
            .args([remote, "../origin.git"])
            .env("GIT_DIR", ".git")
            .env("GIT_WORK_TREE", ".")
            .env("GIT_INDEX_FILE", ".git/index")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        hook.stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let output = hook.wait_with_output().unwrap();
        assert_eq!(output.status.success(), success, "{input}: {output:?}");
        self.assert_calls(expected);
    }
}

fn update(branch: &str, old: &str, new: &str) -> String {
    format!("HEAD {new} refs/heads/{branch} {old}\n")
}

#[test]
fn docs_push_is_blocked_on_check_failure_and_can_be_retried() {
    let repo = Repo::new();
    let base = repo.commit("README.md", "base");
    repo.git(&["clone", "--quiet", "--bare", ".", "../origin.git"]);
    repo.commit("docs/two words\n三.md", "text");
    fs::remove_file(repo.work().join("README.md")).unwrap();
    let tip = repo.commit("docs/design/new.pen", "design");
    let hooks = support::workspace_root().join(".githooks");
    repo.git(&["--git-dir=../origin.git", "branch", "topic", &base]);
    let push = |refs: &[&str], success: bool, check: &str, expected: &str| {
        let output = repo
            .command("git")
            .arg("-c")
            .arg(format!("core.hooksPath={}", hooks.display()))
            .args(["push", "--quiet", "../origin.git"])
            .args(refs)
            .output()
            .unwrap();
        assert_eq!(output.status.success(), success, "{output:?}");
        repo.assert_calls(check);
        assert_eq!(
            repo.git(&["--git-dir=../origin.git", "rev-parse", "refs/heads/main"]),
            expected
        );
    };
    let main = "HEAD:refs/heads/main";
    let topic = "HEAD^:refs/heads/topic";
    push(&["HEAD^:refs/heads/main"], false, "", &base);
    push(&[topic], false, "", &base);
    push(&[main, topic], false, "", &base);
    assert_eq!(
        repo.git(&["--git-dir=../origin.git", "rev-parse", "refs/heads/topic"]),
        base
    );
    let fail = repo.0.path().join("fail");
    fs::write(&fail, "").unwrap();
    push(&[main], false, DOCS, &base);
    fs::remove_file(fail).unwrap();
    push(&[main], true, DOCS, &tip);
}

#[test]
fn main_and_topic_check_only_changed_packages_and_stop_on_format_errors() {
    let repo = Repo::new();
    repo.commit("crates/a/Cargo.toml", "[package]");
    repo.commit("crates/b/Cargo.toml", "[package]");
    let base = repo.commit("crates/b/src/lib.rs", "untouched");
    let code = repo.commit("crates/a/src/lib.rs", "changed");
    let docs = repo.commit("README.md", "notes");
    let main = update("main", &base, &docs);
    let branch = update("topic", &base, &docs);
    let calls = format!("fmt crates/a/src/lib.rs\n{CHECK} crates/a/Cargo.toml");
    repo.check(&main, &calls);
    repo.check(&branch, &calls);
    repo.check(&format!("{main}{branch}"), &calls);
    repo.check(&update("main", &code, &docs), DOCS);
    let fail = repo.0.path().join("fmt-fail");
    fs::write(&fail, "").unwrap();
    repo.expect(&main, false, "fmt crates/a/src/lib.rs");
    fs::remove_file(fail).unwrap();
    repo.check(&main, &calls);
}

#[test]
fn moves_check_both_packages_while_deletions_and_assets_do_not_run_rustfmt() {
    let repo = Repo::new();
    repo.commit("crates/a/Cargo.toml", "[package]");
    repo.commit("crates/a/tests/nested/Cargo.toml", "[package]");
    repo.commit("examples/b/Cargo.toml", "[package]");
    let base = repo.commit("crates/a/tests/nested/old.rs", "code");
    repo.git(&["mv", "crates/a/tests/nested/old.rs", "examples/b/new.rs"]);
    let moved = repo.commit("examples/b/new.rs", "code");
    repo.check(
        &update("main", &base, &moved),
        &format!("fmt examples/b/new.rs\n{CHECK} crates/a/tests/nested/Cargo.toml\n{CHECK} examples/b/Cargo.toml"),
    );
    repo.git(&["rm", "examples/b/new.rs"]);
    let deleted = repo.commit("crates/a/assets/styles.css", "css");
    repo.check(
        &update("main", &moved, &deleted),
        &format!("{CHECK} crates/a/Cargo.toml\n{CHECK} examples/b/Cargo.toml"),
    );
}

#[test]
fn new_topic_uses_remote_main_and_unknown_baseline_blocks_without_running_cargo() {
    let repo = Repo::new();
    repo.commit("crates/a/Cargo.toml", "[package]");
    let base = repo.commit("crates/a/unrelated.rs", "untouched");
    repo.git(&["remote", "add", "origin", "../source.git"]);
    repo.git(&["remote", "set-url", "--push", "origin", "../origin.git"]);
    repo.git(&["update-ref", "refs/remotes/origin/main", &base]);
    let tip = repo.commit("crates/a/new.rs", "changed");
    let zero = "0".repeat(tip.len());
    let topic = update("topic", &zero, &tip);
    let calls = format!("fmt crates/a/new.rs\n{CHECK} crates/a/Cargo.toml");
    repo.check(&topic, &calls);
    repo.expect_remote("../origin.git", &topic, true, &calls);
    repo.expect(&update("main", &"f".repeat(tip.len()), &tip), false, "");
    repo.check(&format!("(delete) {zero} refs/heads/main {tip}\n"), "");
    repo.check(
        &update("main", &zero, &tip),
        &format!("fmt crates/a/new.rs\nfmt crates/a/unrelated.rs\n{ALL} crates/a/Cargo.toml"),
    );
}

#[test]
fn extra_targets_apply_only_to_the_package_with_test_or_example_changes() {
    let repo = Repo::new();
    repo.commit("crates/a/Cargo.toml", "[package]");
    let base = repo.commit("examples/b/Cargo.toml", "[package]");
    repo.commit("crates/a/src/lib.rs", "lib");
    repo.commit("crates/a/src/item/tests_async_options.rs", "test");
    let mixed = repo.commit("examples/b/src/main.rs", "main");
    repo.check(
        &update("main", &base, &mixed),
        &format!("fmt crates/a/src/item/tests_async_options.rs\nfmt crates/a/src/lib.rs\nfmt examples/b/src/main.rs\n{ALL} crates/a/Cargo.toml\n{CHECK} examples/b/Cargo.toml"),
    );
    let example = repo.commit("examples/b/examples/demo.rs", "demo");
    repo.check(
        &update("main", &mixed, &example),
        &format!("fmt examples/b/examples/demo.rs\n{ALL} examples/b/Cargo.toml"),
    );
}

#[test]
fn deleting_a_member_manifest_checks_its_workspace() {
    let repo = Repo::new();
    repo.commit("crates/a/Cargo.toml", "[package]");
    let base = repo.commit("clients/core/Cargo.toml", "[package]");
    repo.git(&["rm", "crates/a/Cargo.toml", "clients/core/Cargo.toml"]);
    let removed = repo.commit("README.md", "changed");
    repo.check(
        &update("main", &base, &removed),
        "metadata --locked --format-version 1\nmetadata --locked --manifest-path clients/Cargo.toml --format-version 1",
    );
}

#[test]
fn workspace_files_and_independent_packages_have_separate_checks() {
    let repo = Repo::new();
    let base = repo.commit("Cargo.toml", "[workspace]");
    let lock = repo.commit("Cargo.lock", "lock");
    repo.check(
        &update("main", &base, &lock),
        "metadata --locked --format-version 1",
    );
    repo.commit("clients/Cargo.toml", "[workspace]");
    repo.commit("clients/core/Cargo.toml", "[package]");
    let client = repo.commit("clients/core/src/lib.rs", "client");
    repo.check(
        &update("main", &lock, &client),
        &format!("fmt clients/core/src/lib.rs\n{ALL} clients/core/Cargo.toml"),
    );
    repo.commit("fuzz/Cargo.toml", "[package]");
    repo.commit(
        "fuzz/rust-toolchain.toml",
        "[toolchain]\nchannel = \"nightly-test\"\n",
    );
    let fuzz = repo.commit("fuzz/fuzz_targets/sample.rs", "target");
    repo.check(
        &update("main", &client, &fuzz),
        "fmt fuzz/fuzz_targets/sample.rs\nrun nightly-test cargo check --locked --manifest-path fuzz/Cargo.toml --bins --tests",
    );
}

#[test]
fn reverted_code_and_non_members_do_not_trigger_workspace_checks() {
    let repo = Repo::new();
    let base = repo.commit("tools/xtask/Cargo.toml", "[package]");
    repo.commit("tools/xtask/src/lib.rs", "temporary");
    repo.git(&["rm", "tools/xtask/src/lib.rs"]);
    let revert = repo.commit(".githooks/pre-push", "script");
    repo.check(&update("main", &base, &revert), "");
    repo.commit("tests/repo/fixtures/sample/Cargo.toml", "[package]");
    let fixture = repo.commit("tests/repo/fixtures/sample/src/main.rs", "template");
    repo.check(
        &update("main", &revert, &fixture),
        "fmt tests/repo/fixtures/sample/src/main.rs",
    );
}

#[test]
fn links_executable_markdown_and_non_design_pen_are_not_documentation_only() {
    let repo = Repo::new();
    let base = repo.commit("crates/a/Cargo.toml", "[package]");
    symlink("Cargo.toml", repo.work().join("crates/a/link.md")).unwrap();
    let link = repo.commit("crates/a/README.md", "docs");
    let check = format!("{CHECK} crates/a/Cargo.toml");
    repo.check(&update("main", &base, &link), &check);
    fs::set_permissions(
        repo.work().join("crates/a/README.md"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let executable = repo.commit("crates/a/README.md", "docs");
    repo.check(&update("main", &link, &executable), &check);
    let other = repo.commit("crates/a/theme.pen", "theme");
    repo.check(
        &update("main", &executable, &other),
        &format!("{CHECK} crates/a/Cargo.toml"),
    );
}
