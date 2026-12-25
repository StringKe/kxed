use crate::support;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use tempfile::TempDir;

const SOURCE: &str = "crates/left/src/lib.rs";
const FIXED: &str = "pub fn fixed() {}\n";

struct Repo(TempDir);

impl Repo {
    fn new() -> Self {
        let repo = Self(tempfile::tempdir().unwrap());
        repo.write(
            "Cargo.toml",
            r#"[workspace]
resolver = "2"
members = ["crates/left", "crates/right"]
default-members = ["crates/left", "crates/right"]
"#,
        );
        repo.write(
            "Cargo.lock",
            r#"version = 4

[[package]]
name = "demo-alpha"
version = "0.1.0"

[[package]]
name = "demo-beta"
version = "0.1.0"
dependencies = ["demo-alpha"]
"#,
        );
        repo.write(
            "crates/left/Cargo.toml",
            r#"[package]
name = "demo-alpha"
version = "0.1.0"
edition = "2024"

[features]
probe = []
"#,
        );
        repo.write(
            "crates/right/Cargo.toml",
            r#"[package]
name = "demo-beta"
version = "0.1.0"
edition = "2024"

[dependencies]
demo-alpha = { path = "../left" }
"#,
        );
        repo.write(
            "crates/right/src/lib.rs",
            "pub fn untouched( ){}\ncompile_error!(\"unchanged-beta\");\n",
        );
        repo.git(&["init", "--quiet", "-b", "main"]);
        repo.git(&["config", "user.name", "xtask"]);
        repo.git(&["config", "user.email", "xtask@example.invalid"]);
        repo.commit("pub fn initial() {}\n");
        repo.git(&["clone", "--quiet", "--bare", ".", "../origin.git"]);
        repo
    }

    fn work(&self) -> PathBuf {
        self.0.path().join("work")
    }

    fn write(&self, file: &str, content: &str) {
        let path = self.work().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn run(&self, program: &str, args: &[&str], error: Option<&str>) -> String {
        let root = self.0.path();
        let mut command = Command::new(program);
        command
            .current_dir(self.work())
            .env_clear()
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("CARGO_HOME", root.join("cargo"))
            .env("CARGO_TARGET_DIR", root.join("target"))
            .env("CARGO_NET_OFFLINE", "true")
            .env("RUSTUP_AUTO_INSTALL", "0");
        for key in ["PATH", "HOME", "RUSTUP_HOME", "RUSTUP_TOOLCHAIN"] {
            if let Some(value) = env::var_os(key) {
                command.env(key, value);
            }
        }
        support::toolchain::prepend_toolchain_bin(&mut command);
        let output = command.args(args).output().unwrap();
        assert_eq!(
            output.status.success(),
            error.is_none(),
            "{program} {args:?}: {output:?}"
        );
        if let Some(message) = error {
            assert!(
                String::from_utf8_lossy(&output.stderr).contains(message),
                "{output:?}"
            );
        }
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn git(&self, args: &[&str]) -> String {
        self.run("git", args, None)
    }

    fn commit(&self, source: &str) -> String {
        self.write(SOURCE, source);
        self.git(&["add", "."]);
        self.git(&["commit", "--no-gpg-sign", "--quiet", "-m", "test"]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn push(&self, expected_remote: &str, error: Option<&str>) {
        let hooks = support::workspace_root().join(".githooks");
        self.run(
            "git",
            &[
                "-c",
                &format!("core.hooksPath={}", hooks.display()),
                "push",
                "--quiet",
                "../origin.git",
                "HEAD:refs/heads/main",
            ],
            error,
        );
        assert_eq!(
            self.git(&["--git-dir=../origin.git", "rev-parse", "refs/heads/main"]),
            expected_remote
        );
    }
}

#[test]
fn parent_cfg_selects_test_targets_for_a_helper_with_an_ordinary_name() {
    let repo = Repo::new();
    let source = "#[cfg(test)]\npub(crate) mod boot;\n";
    let helper = "crates/left/src/boot.rs";
    repo.write(helper, "#[test]\nfn starts() {}\n");
    let accepted = repo.commit(source);
    repo.push(&accepted, None);

    repo.write(helper, "compile_error!(\"broken-boot-helper\");\n");
    repo.commit(source);
    repo.run("cargo", &["check", "--locked", "-p", "demo-alpha"], None);
    repo.push(&accepted, Some("broken-boot-helper"));
}

#[test]
fn main_checks_only_the_changed_crate_and_compiles_the_pushed_revision() {
    let repo = Repo::new();
    repo.run(
        "cargo",
        &["check", "--locked", "-p", "demo-beta"],
        Some("unchanged-beta"),
    );
    let accepted = repo.commit("pub fn changed() {}\n");
    repo.push(&accepted, None);

    repo.commit("pub fn malformed( ){}\n");
    repo.push(&accepted, Some("rustfmt"));

    repo.commit("#[cfg(feature = \"probe\")]\ncompile_error!(\"broken-alpha-probe\");\n");
    repo.run("cargo", &["check", "--locked", "-p", "demo-alpha"], None);
    repo.write(SOURCE, FIXED);
    repo.run(
        "cargo",
        &[
            "check",
            "--locked",
            "--all-features",
            "--all-targets",
            "-p",
            "demo-alpha",
        ],
        None,
    );
    repo.push(&accepted, Some("broken-alpha-probe"));

    let repaired = repo.commit(FIXED);
    repo.push(&repaired, None);

    let test = "crates/left/tests/probe.rs";
    repo.write(test, "compile_error!(\"broken-alpha-test\");\n");
    repo.commit(FIXED);
    repo.push(&repaired, Some("broken-alpha-test"));

    repo.write(test, "#[test]\nfn probe() {}\n");
    let tested = repo.commit(FIXED);
    repo.push(&tested, None);

    fs::remove_file(repo.work().join("crates/right/Cargo.toml")).unwrap();
    repo.commit(FIXED);
    repo.push(&tested, Some("crates/right/Cargo.toml"));
}
