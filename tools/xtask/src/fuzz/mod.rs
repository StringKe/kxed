mod lock;
mod run;
#[cfg(test)]
mod tests;

use crate::support;
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::path::Path;
use std::process::{Command, Stdio};

pub const USAGE: &str = "fuzz list [--json] | lock | check | run [--seconds <n>] [--target <name>]... [--jobs <k>] | replay | cmin --target <name>";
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

/// gate 的 `fuzz-check`：只用 `cargo metadata` 核对派生锁，不编译 fuzz workspace。
pub fn check() -> Result<()> {
    lock::check()
}

#[derive(Debug, PartialEq)]
pub(super) struct Target {
    pub name: String,
    pub max_len: u64,
}

fn list(args: &[String]) -> Result<()> {
    let json = match args {
        [] => false,
        [flag] if flag == "--json" => true,
        _ => bail!("usage: cargo xtask fuzz list [--json]"),
    };
    let names: Vec<String> = targets()?.into_iter().map(|target| target.name).collect();
    if json {
        println!("{}", serde_json::to_string(&names)?);
    } else {
        names.iter().for_each(|name| println!("{name}"));
    }
    Ok(())
}

fn cmin_target(args: &[String]) -> Result<String> {
    match args {
        [flag, name] if flag == "--target" => Ok(name.clone()),
        _ => bail!("usage: cargo xtask fuzz cmin --target <name>"),
    }
}

fn targets() -> Result<Vec<Target>> {
    parse_targets(&metadata(&support::workspace_root(), Some(MANIFEST))?)
}

pub(super) fn metadata(root: &Path, manifest: Option<&str>) -> Result<Value> {
    let mut command = Command::new("cargo");
    command.current_dir(root).args([
        "metadata",
        "--locked",
        "--all-features",
        "--format-version",
        "1",
    ]);
    if let Some(manifest) = manifest {
        command.args(["--manifest-path", manifest]);
    }
    // stdout 只留结果，`fuzz list --json` 的输出直接写进 CI 的 matrix。
    eprintln!("+ {}", support::command_display(&command));
    let output = command
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| format!("could not run {}", support::command_display(&command)))?;
    if !output.status.success() {
        match manifest {
            Some(_) => bail!("fuzz/Cargo.lock is missing or stale; run `cargo xtask fuzz lock`"),
            None => bail!(
                "{} returned {}",
                support::command_display(&command),
                output.status
            ),
        }
    }
    serde_json::from_slice(&output.stdout).context("invalid cargo metadata")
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

/// `fuzz/rust-toolchain.toml` 只需要 `channel` 一项，按行读取即可，不为此引入 toml 解析依赖。
pub(super) fn parse_channel(toolchain: &str) -> Result<String> {
    toolchain
        .lines()
        .filter_map(|line| line.trim().strip_prefix("channel"))
        .filter_map(|rest| rest.trim_start().strip_prefix('='))
        .map(|value| value.trim().trim_matches('"').to_string())
        .find(|channel| !channel.is_empty())
        .context("fuzz/rust-toolchain.toml has no channel")
}
