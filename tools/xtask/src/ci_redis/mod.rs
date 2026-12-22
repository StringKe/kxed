//! GitHub Actions 与本地复现共用的 Redis/Valkey 多进程与跨连接集成测试入口。

mod preflight;
mod suites;
#[cfg(test)]
mod tests;

use crate::doctor;
use crate::support;
use anyhow::{bail, Context, Result};
use preflight::{preflight_redis, resolve_env};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use std::time::Instant;
use suites::{all_suite_names, Suite, REQUIRED_SUITES, ROLE_SPLIT_FILTER, ROLE_SPLIT_SUITE};

pub const USAGE: &str = "ci-redis [--url <redis-url>] [--only <suite>] [--list]";

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) url: Option<String>,
    pub(crate) only: Option<String>,
    pub(crate) list: bool,
}

impl Options {
    pub(crate) fn parse(args: impl IntoIterator<Item = String>) -> Result<Self> {
        let mut opts = Self::default();
        let mut iter = args.into_iter();
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--list" => opts.list = true,
                "--url" => {
                    let value = iter.next().context("--url requires a Redis/Valkey URL")?;
                    if opts.url.replace(value).is_some() {
                        bail!("--url may only be specified once");
                    }
                }
                "--only" => {
                    let value = iter.next().context("--only requires a suite name")?;
                    if opts.only.replace(value).is_some() {
                        bail!("--only may only be specified once");
                    }
                }
                other => bail!("unknown option {other}; usage: cargo xtask {USAGE}"),
            }
        }
        if opts.list && opts.only.is_some() {
            bail!("--list and --only cannot be combined");
        }
        if let Some(only) = &opts.only {
            if only != ROLE_SPLIT_SUITE && !REQUIRED_SUITES.iter().any(|suite| suite.name == only) {
                bail!(
                    "unknown suite `{only}`; choose one of: {}",
                    all_suite_names().join(", ")
                );
            }
        }
        Ok(opts)
    }
}

pub(crate) fn role_split_target_exists(root: &Path) -> bool {
    root.join("crates/kxed/tests/role_split_processes.rs")
        .is_file()
        || root
            .join("crates/kxed/tests/role_split_processes/main.rs")
            .is_file()
}

pub(crate) fn has_listed_tests(stdout: &str) -> bool {
    stdout.lines().any(|line| !line.trim().is_empty())
}

fn run_role_split_suite(
    root: &Path,
    env: &BTreeMap<String, String>,
    explicit: bool,
) -> Result<bool> {
    if !role_split_target_exists(root) {
        if explicit {
            bail!(
                "suite `{ROLE_SPLIT_SUITE}` requested explicitly, but `crates/kxed/tests/role_split_processes` does not exist on this branch"
            );
        }
        println!(
            "SKIP (reserved) {ROLE_SPLIT_SUITE}: crates/kxed/tests/role_split_processes not present yet"
        );
        return Ok(false);
    }
    let mut probe = Command::new("cargo");
    probe
        .current_dir(root)
        .args([
            "nextest",
            "list",
            "--no-pager",
            "--message-format",
            "oneline",
            "--locked",
            "-p",
            "kxed",
            "--all-features",
            "--test",
            "role_split_processes",
            "--run-ignored",
            "all",
            "-E",
            ROLE_SPLIT_FILTER,
        ])
        .envs(env);
    let listed = support::output(&mut probe)?;
    let has_tests = has_listed_tests(&String::from_utf8_lossy(&listed.stdout));
    if !has_tests {
        if explicit {
            bail!(
                "suite `{ROLE_SPLIT_SUITE}` requested explicitly, but no tests in `role_split_processes` matched `{ROLE_SPLIT_FILTER}`"
            );
        }
        println!(
            "SKIP (reserved) {ROLE_SPLIT_SUITE}: role_split_processes has no tests matching `{ROLE_SPLIT_FILTER}` yet"
        );
        return Ok(false);
    }
    let mut run = Command::new("cargo");
    run.current_dir(root)
        .args([
            "nextest",
            "run",
            "--locked",
            "--no-tests",
            "fail",
            "--test-threads",
            "1",
            "-p",
            "kxed",
            "--all-features",
            "--test",
            "role_split_processes",
            "--run-ignored",
            "all",
            "-E",
            ROLE_SPLIT_FILTER,
        ])
        .envs(env);
    support::run(&mut run)?;
    Ok(true)
}

fn print_list(root: &Path) {
    for suite in REQUIRED_SUITES {
        println!(
            "{} [required] ({}) - {}",
            suite.name, suite.env_var, suite.description
        );
    }
    let status = if role_split_target_exists(root) {
        "reserved:target-present"
    } else {
        "reserved:pending"
    };
    println!(
        "{ROLE_SPLIT_SUITE} [{status}] (KXED_TEST_TASK_REDIS_URL) - web+worker Redis 协同多进程集成测试（合入 role_split_processes 后自动启用）"
    );
}

pub fn run(args: Vec<String>) -> Result<()> {
    let opts = Options::parse(args)?;
    let root = support::workspace_root();
    if opts.list {
        print_list(&root);
        return Ok(());
    }
    if doctor::probe(&[&["cargo", "nextest", "--version"]]).is_none() {
        bail!("cargo-nextest is required; install with `cargo install --locked cargo-nextest`");
    }
    let current: BTreeMap<String, String> = std::env::vars().collect();
    let env = resolve_env(opts.url.as_deref(), &current)?;
    preflight_redis(&env)?;

    let started = Instant::now();
    let mut ran = Vec::new();
    match opts.only.as_deref() {
        Some(ROLE_SPLIT_SUITE) => {
            run_role_split_suite(&root, &env, true)?;
            ran.push(ROLE_SPLIT_SUITE);
        }
        Some(selected) => {
            let suite = REQUIRED_SUITES
                .iter()
                .find(|suite| suite.name == selected)
                .expect("validated by Options::parse");
            run_suite(&root, suite, &env)?;
            ran.push(suite.name);
        }
        None => {
            for suite in REQUIRED_SUITES {
                run_suite(&root, suite, &env)?;
                ran.push(suite.name);
            }
            if run_role_split_suite(&root, &env, false)? {
                ran.push(ROLE_SPLIT_SUITE);
            }
        }
    }
    println!(
        "PASS ci-redis: {} suite(s) passed in {:.1}s ({})",
        ran.len(),
        started.elapsed().as_secs_f64(),
        ran.join(", ")
    );
    Ok(())
}

fn run_suite(root: &Path, suite: &Suite, env: &BTreeMap<String, String>) -> Result<()> {
    println!("=== ci-redis: {} ===", suite.name);
    let mut command = Command::new("cargo");
    command.current_dir(root).args(suite.args).envs(env);
    support::run(&mut command).with_context(|| format!("ci-redis suite `{}` failed", suite.name))
}
