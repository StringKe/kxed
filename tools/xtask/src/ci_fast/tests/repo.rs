use crate::support;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};
use tempfile::TempDir;

pub(super) struct Repo(pub(super) TempDir);

impl Repo {
    pub(super) fn new() -> Self {
        let repo = Self(tempfile::tempdir().unwrap());
        fs::create_dir(repo.work()).unwrap();
        repo.git(&["init", "--quiet", "-b", "main"]);
        repo.git(&["config", "user.name", "xtask"]);
        repo.git(&["config", "user.email", "xtask@example.invalid"]);
        repo.git(&["config", "commit.gpgSign", "false"]);
        repo
    }

    pub(super) fn for_pushes() -> Self {
        let repo = Self::new();
        fs::create_dir_all(repo.work().join("docs/design")).unwrap();
        for (name, script) in [
            (
                "rustup",
                r#"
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
                r#"
for file in "$@"; do
  case "$file" in *.rs) echo "fmt ${file#*/tree/}" >> "$HOME/calls" ;; esac
done
test ! -e "$HOME/fmt-fail"
"#,
            ),
            (
                "cargo",
                r#"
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
            repo.script(name, script);
        }
        repo
    }

    pub(super) fn commit(&self, path: &str, content: &str) -> String {
        self.write(path, content);
        self.git(&["add", "-A"]);
        self.git(&["commit", "--quiet", "-m", "test"]);
        self.git(&["rev-parse", "HEAD"]).trim().to_owned()
    }

    pub(super) fn assert_calls(&self, expected: &str) {
        let calls = self.0.path().join("calls");
        assert_eq!(
            fs::read_to_string(&calls).unwrap_or_default().trim(),
            expected
        );
        fs::write(calls, "").unwrap();
    }

    pub(super) fn work(&self) -> PathBuf {
        self.0.path().join("work")
    }

    pub(super) fn write(&self, file: &str, content: &str) {
        let path = self.work().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    pub(super) fn script(&self, name: &str, script: &str) {
        let path = self.0.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    pub(super) fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let home = self.0.path();
        let path = support::toolchain::path_with_bin_first(home, env::var_os("PATH").as_deref());
        let mut cmd = Command::new(program);
        cmd.current_dir(self.work())
            .env_clear()
            .env("HOME", home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("PATH", path.unwrap());
        cmd
    }

    pub(super) fn run(&self, args: &[&str]) -> Output {
        self.command("git").args(args).output().unwrap()
    }

    pub(super) fn git(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }
}
