use super::repo::Repo;
use crate::support;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::process::{Command, Stdio};

const DOCS: &str = "xtask docs-check --strict-prose";
const CHECK: &str = "check --locked --all-features --manifest-path";
const ALL: &str = "check --locked --all-features --all-targets --manifest-path";

impl Repo {
    fn check(&self, input: &str, expected: &str) {
        self.expect(input, true, expected);
    }

    fn expect(&self, input: &str, success: bool, expected: &str) {
        self.expect_remote("origin", input, success, expected);
    }

    fn expect_remote(&self, remote: &str, input: &str, success: bool, expected: &str) {
        let mut hook = self.hook(remote);
        hook.env("GIT_DIR", ".git")
            .env("GIT_WORK_TREE", ".")
            .env("GIT_INDEX_FILE", ".git/index");
        self.expect_hook(hook, input, success, expected);
    }

    fn hook(&self, remote: &str) -> Command {
        let mut cmd = self.command(support::workspace_root().join(".githooks/pre-push"));
        cmd.args([remote, "../origin.git"])
            .env("CARGO_TARGET_DIR", self.0.path().join("cache"));
        cmd
    }

    fn expect_hook(&self, mut cmd: Command, input: &str, success: bool, expected: &str) {
        let mut hook = cmd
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
fn hook_prefers_the_active_toolchain_over_a_cargo_shim() {
    let repo = Repo::for_pushes();
    let base = repo.commit("README.md", "base");
    let tip = repo.commit("README.md", "update");
    repo.script("cargo", r#"echo shim >> "$HOME/calls""#);
    for bin in ["stable", "path with spaces", "工具链/bin"] {
        repo.script("rustup", &format!(r#"echo "$HOME/{bin}/$2""#));
        repo.script(
            &format!("{bin}/cargo"),
            &format!(r#"echo "{bin}" >> "$HOME/calls""#),
        );
        repo.check(&update("main", &base, &tip), bin);
    }
}

#[test]
fn nested_git_reads_its_own_index_for_every_hook_location_subset() {
    let repo = Repo::for_pushes();
    let base = repo.commit("README.md", "base");
    let tip = repo.commit("README.md", "update");
    repo.git(&["init", "--quiet", "../nested"]);
    fs::write(repo.0.path().join("nested/child"), "").unwrap();
    repo.git(&["-C", "../nested", "add", "child"]);
    repo.script(
        "cargo",
        r#"echo "$GIT_AUTHOR_NAME" >> "$HOME/calls"
git -C "$HOME/nested" ls-files >> "$HOME/calls""#,
    );
    let vars = [
        ("GIT_DIR", ".git"),
        ("GIT_WORK_TREE", "."),
        ("GIT_INDEX_FILE", ".git/index"),
    ];
    for mask in 0..1 << vars.len() {
        let mut hook = repo.hook("origin");
        hook.env("GIT_AUTHOR_NAME", "tester");
        for (i, (key, path)) in vars.iter().enumerate() {
            if mask & 1 << i != 0 {
                hook.env(key, repo.work().join(path));
            }
        }
        repo.expect_hook(hook, &update("main", &base, &tip), true, "tester\nchild");
    }
}

#[test]
fn docs_ranges_share_one_strict_check_across_ref_order_and_deletions() {
    let repo = Repo::for_pushes();
    repo.script("cargo", r#"echo "$*" >> "$HOME/calls""#);
    let base = repo.commit("README.md", "base");
    let middle = repo.commit("docs/a b\n三.md", "update");
    let tip = repo.commit("docs/design/item.pen", "drawing");
    let main = update("main", &base, &tip);
    let topic = update("topic", &middle, &tip);
    let delete = update("old", &middle, &"0".repeat(tip.len()));
    for refs in [
        &main,
        &topic,
        &format!("{main}{topic}"),
        &format!("{topic}{main}"),
    ] {
        for input in [
            refs.clone(),
            format!("{delete}{refs}"),
            format!("{refs}{delete}"),
        ] {
            repo.check(&input, DOCS);
        }
    }
}

#[test]
fn docs_push_is_blocked_on_check_failure_and_can_be_retried() {
    let repo = Repo::for_pushes();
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
            .env("CARGO_TARGET_DIR", repo.0.path().join("cache"))
            .arg("-c")
            .arg(format!("core.hooksPath={}", hooks.display()))
            .args(["push", "--quiet", "../origin.git"])
            .args(refs)
            .output()
            .unwrap();
        assert_eq!(output.status.success(), success, "{output:?}");
        repo.assert_calls(check);
        assert_eq!(
            repo.git(&["--git-dir=../origin.git", "rev-parse", "refs/heads/main"])
                .trim(),
            expected
        );
    };
    let main = "HEAD:refs/heads/main";
    let topic = "HEAD^:refs/heads/topic";
    push(&["HEAD^:refs/heads/main"], false, "", &base);
    push(&[topic], false, "", &base);
    push(&[main, topic], false, "", &base);
    assert_eq!(
        repo.git(&["--git-dir=../origin.git", "rev-parse", "refs/heads/topic"])
            .trim(),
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
    let repo = Repo::for_pushes();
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
    let repo = Repo::for_pushes();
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
fn livecell_web_changes_run_the_frontend_check_before_cargo() {
    let repo = Repo::for_pushes();
    repo.commit(".gitignore", "node_modules/");
    let base = repo.commit("crates/livecell/Cargo.toml", "[package]");
    let web = repo.commit("crates/livecell/web/package.json", "{}");
    let push = update("main", &base, &web);
    repo.expect(&push, false, "");
    repo.script(
        "work/crates/livecell/web/node_modules/.bin/vp",
        r#"echo "vp $* in ${PWD##*/crates/}" >> "$HOME/calls"
test ! -e "$HOME/vp-fail""#,
    );
    let vp = "vp check in livecell/web";
    let cases = "vp test run a11y focus keyboard select-combobox select-keys action-bar color-picker.browser cascader.browser page-landing in livecell/web";
    let calls = format!("{vp}\n{cases}\n{CHECK} crates/livecell/Cargo.toml");
    repo.check(&push, &calls);
    repo.write("crates/livecell/web/draft.ts", "uncommitted");
    repo.check(&push, &calls);
    let fail = repo.0.path().join("vp-fail");
    fs::write(&fail, "").unwrap();
    repo.expect(&push, false, vp);
    fs::remove_file(fail).unwrap();
    let rust = repo.commit("crates/livecell/src/lib.rs", "lib");
    repo.commit("README.md", "notes");
    let code = repo.commit("crates/livecell/src/lib.rs", "changed");
    repo.check(
        &update("main", &rust, &code),
        &format!("fmt crates/livecell/src/lib.rs\n{CHECK} crates/livecell/Cargo.toml"),
    );
}

#[test]
fn new_topic_uses_remote_main_and_unknown_baseline_blocks_without_running_cargo() {
    let repo = Repo::for_pushes();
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
    let repo = Repo::for_pushes();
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
    let repo = Repo::for_pushes();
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
    let repo = Repo::for_pushes();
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
    let repo = Repo::for_pushes();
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
    let repo = Repo::for_pushes();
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
