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
const FAST: &str = "xtask ci-fast";
const FMT: &str = "fmt --all -- --check";

struct Repo(TempDir);

impl Repo {
    fn new() -> Self {
        let repo = Self(tempfile::tempdir().unwrap());
        fs::create_dir_all(repo.work().join("docs/design")).unwrap();
        for (name, script) in [
            ("rustup", "#!/bin/sh\necho \"$HOME/cargo\"\n"),
            (
                "cargo",
                r#"#!/bin/sh
test -z "$GIT_DIR$GIT_INDEX_FILE$GIT_WORK_TREE$GIT_CONFIG_PARAMETERS" || exit 98
echo "$*" >> "$HOME/calls"
if [ "$1 $2" = "xtask docs-check" ]; then
  test "$CARGO_TARGET_DIR" = "$HOME/cache/docs-check" || exit 97
else
  test "$CARGO_TARGET_DIR" = "$HOME/cache" || exit 96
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
        let mut hook = self
            .command(support::workspace_root().join(".githooks/pre-push"))
            .args(["origin", "../origin.git"])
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
        assert!(output.status.success(), "{input}: {output:?}");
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
fn every_commit_and_pushed_ref_counts_even_when_code_is_reverted() {
    let repo = Repo::new();
    let base = repo.commit("lib.rs", "old");
    let code = repo.commit("lib.rs", "new");
    let docs = repo.commit("README.md", "docs");
    let main = update("main", &code, &docs);
    let branch = update("topic", &base, &docs);
    repo.check(&main, DOCS);
    repo.check(&update("topic", &code, &docs), DOCS);
    repo.check(&branch, FMT);
    repo.check(&format!("{main}{branch}"), FAST);
    repo.check(&format!("{branch}{main}"), FAST);
    repo.check(&update("main", &base, &docs), FAST);
    let revert = repo.commit("lib.rs", "old");
    repo.check(&update("main", &base, &revert), FAST);
    let zero = "0".repeat(base.len());
    repo.check(&update("main", &zero, &revert), FAST);
    repo.check(&update("main", &"f".repeat(base.len()), &revert), FAST);
    repo.check(&format!("(delete) {zero} refs/heads/main {revert}\n"), "");
    repo.git(&["checkout", "-q", "-b", "diverged", &code]);
    let divergent = repo.commit("other.md", "docs");
    repo.check(&update("main", &docs, &divergent), FAST);
}

#[test]
fn renamed_code_executables_symlinks_and_unrelated_pen_files_need_fast_checks() {
    let repo = Repo::new();
    let base = repo.commit("lib.rs", "code");
    repo.git(&["mv", "lib.rs", "lib.md"]);
    let renamed = repo.commit("lib.md", "code");
    repo.check(&update("main", &base, &renamed), FAST);
    fs::set_permissions(
        repo.work().join("lib.md"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let executable = repo.commit("lib.md", "code");
    repo.check(&update("main", &renamed, &executable), FAST);
    symlink("lib.md", repo.work().join("link.md")).unwrap();
    let link = repo.commit("README.md", "docs");
    repo.check(&update("main", &executable, &link), FAST);
    let other = repo.commit("docs/tool.pen", "other");
    repo.check(&update("main", &link, &other), FAST);
}
