mod cdylib;
mod lock;
mod run;

pub(crate) use lock::drift;
mod stats;
#[cfg(test)]
mod tests;

use crate::support::{self, evidence::StepRecord};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::path::Path;

pub const USAGE: &str = "fuzz list | lock | check | run [--seconds <n>] [--target <name>]... [--jobs <k>] | replay | cmin --target <name>";
const MANIFEST: &str = "fuzz/Cargo.toml";
const PACKAGE: &str = "kxed-fuzz";
const DEFAULT_MAX_LEN: u64 = 4096;

pub fn run(args: Vec<String>) -> Result<()> {
    let mut args = args.into_iter();
    let command = args.next();
    let rest: Vec<String> = args.collect();
    match command.as_deref() {
        Some("list") => list(&rest),
        Some("lock") if rest.is_empty() => lock::derive(),
        Some("check") if rest.is_empty() => check(),
        Some("run") => run::fuzz(&run::Options::parse(&rest)?),
        Some("replay") if rest.is_empty() => run::replay(),
        Some("cmin") => run::cmin(&cmin_target(&rest)?),
        _ => bail!("usage: cargo xtask {USAGE}"),
    }
}

/// gate 的 `fuzz-check`：核对派生锁、格式与依赖图里的 cdylib，再用 nightly `cargo check` 编译全部 target 与种子、回归测试，不链接、不跑 libFuzzer。
pub fn check() -> Result<()> {
    lock::check()?;
    let root = support::workspace_root();
    support::run(&mut fmt_command(&root))?;
    cdylib::check(&root)?;
    support::run(&mut check_command(&root, &run::channel(&root)?))
}

/// 根 `cargo fmt --all` 不进独立 workspace；在仓库根运行，rustfmt 与根门禁的 `fmt` 步同一个 toolchain。
pub(super) fn fmt_command(root: &Path) -> std::process::Command {
    let mut command = std::process::Command::new("cargo");
    command
        .current_dir(root)
        .args(["fmt", "--manifest-path", MANIFEST, "--all", "--", "--check"]);
    command
}

pub(super) fn check_command(root: &Path, channel: &str) -> std::process::Command {
    let mut command = run::nightly(root, channel);
    command.env("CARGO_INCREMENTAL", "0").args([
        "check",
        "--locked",
        "--manifest-path",
        MANIFEST,
        "--bins",
        "--tests",
    ]);
    command
}

/// verify-all 的 fuzz 阶段：全部 target 各跑 `seconds` 秒，逐个记录。
pub fn run_recorded(seconds: u64) -> Result<Vec<StepRecord>> {
    run::records(&run::Options::every_target(seconds))
}

pub const DEFAULT_SECONDS: u64 = run::DEFAULT_SECONDS;

#[derive(Debug, PartialEq)]
pub(super) struct Target {
    pub name: String,
    pub max_len: u64,
}

fn list(args: &[String]) -> Result<()> {
    if !args.is_empty() {
        bail!("usage: cargo xtask fuzz list");
    }
    targets()?
        .into_iter()
        .for_each(|target| println!("{}", target.name));
    Ok(())
}

fn cmin_target(args: &[String]) -> Result<String> {
    match args {
        [flag, name] if flag == "--target" => Ok(name.clone()),
        _ => bail!("usage: cargo xtask fuzz cmin --target <name>"),
    }
}

fn targets() -> Result<Vec<Target>> {
    parse_targets(&fuzz_metadata(&support::workspace_root())?)
}

pub(super) fn fuzz_metadata(root: &Path) -> Result<Value> {
    support::metadata(root, Some(MANIFEST))
        .context("fuzz/Cargo.lock is missing or stale; run `cargo xtask fuzz lock`")
}

/// target 与 `-max_len` 都从 `fuzz/Cargo.toml` 推导，新增 target 不需要改 xtask。
pub(super) fn parse_targets(metadata: &Value) -> Result<Vec<Target>> {
    let package = metadata["packages"]
        .as_array()
        .context("cargo metadata omitted packages")?
        .iter()
        .find(|package| package["name"] == PACKAGE)
        .with_context(|| format!("{MANIFEST} does not define package {PACKAGE}"))?;
    let mut targets: Vec<Target> = package["targets"]
        .as_array()
        .context("cargo metadata omitted targets")?
        .iter()
        .filter(|target| {
            target["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"))
        })
        .filter_map(|target| target["name"].as_str())
        .map(|name| Target {
            name: name.to_string(),
            max_len: package["metadata"][PACKAGE]["max-len"][name]
                .as_u64()
                .unwrap_or(DEFAULT_MAX_LEN),
        })
        .collect();
    targets.sort_by(|left, right| left.name.cmp(&right.name));
    if let Some(table) = package["metadata"][PACKAGE]["max-len"].as_object() {
        for (name, value) in table {
            if !targets.iter().any(|target| &target.name == name) {
                bail!("{MANIFEST} sets max-len for unknown fuzz target {name}");
            }
            if value.as_u64().is_none_or(|len| len == 0) {
                bail!("{MANIFEST} max-len for {name} must be a positive integer");
            }
        }
    }
    if targets.is_empty() {
        bail!("{MANIFEST} defines no fuzz target");
    }
    Ok(targets)
}
