//! 不启动服务地核对一个应用的配置：构建目标 binary，再运行 `<binary> config check`，退出码原样透传（0 或 78）。

use crate::support;
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const USAGE: &str = "config-check <package> [--env <environment>]";

pub fn run(args: Vec<String>) -> Result<()> {
    let (package, environment) = parse(&args)?;
    let root = support::workspace_root();
    support::run(
        Command::new("cargo")
            .current_dir(&root)
            .args(["build", "--locked", "-p", &package]),
    )?;
    let metadata = support::cargo_metadata(&root)?;
    let (binary, directory) = binary(&metadata, &package)?;
    let mut command = check_command(&binary, &directory);
    if let Some(environment) = &environment {
        command.env("KXED_ENV", environment);
    }
    println!("+ {}", support::command_display(&command));
    let status = command
        .status()
        .with_context(|| format!("could not run {}", binary.display()))?;
    std::process::exit(status.code().unwrap_or(1));
}

/// 教程接线的预检必须以 0 退出；binary 由调用方先构建，失败时带上预检报告。
pub(crate) fn expect_pass(package: &str, env: &[(&str, &str)]) -> Result<()> {
    let (output, report) = check(package, env, &[])?;
    ensure!(
        output.status.success(),
        "{package} config check exited with {}:\n{report}",
        output.status
    );
    println!("PASS: {package} config check");
    Ok(())
}

/// 缺配置让 section 校验或 `App::provide_with` 失败时，预检同样以 78 退出并打印 FAIL 报告。
pub(crate) fn expect_fail(package: &str, env: &[(&str, &str)], unset: &[&str]) -> Result<()> {
    let (output, report) = check(package, env, unset)?;
    ensure!(
        output.status.code() == Some(78) && report.contains("config check: FAIL"),
        "{package} config check with {unset:?} unset must exit 78 with a FAIL report, got {}:\n{report}",
        output.status
    );
    println!("PASS: {package} config check rejects missing {unset:?}");
    Ok(())
}

fn check(
    package: &str,
    env: &[(&str, &str)],
    unset: &[&str],
) -> Result<(std::process::Output, String)> {
    let metadata = support::cargo_metadata(&support::workspace_root())?;
    let (binary, directory) = binary(&metadata, package)?;
    let mut command = check_command(&binary, &directory);
    command.envs(env.iter().copied());
    for name in unset {
        command.env_remove(name);
    }
    let output = command
        .output()
        .with_context(|| format!("could not run {}", binary.display()))?;
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok((output, report))
}

fn check_command(binary: &Path, directory: &Path) -> Command {
    let mut command = Command::new(binary);
    command.current_dir(directory).args(["config", "check"]);
    command
}

pub(crate) fn parse(args: &[String]) -> Result<(String, Option<String>)> {
    match args {
        [package] => Ok((package.clone(), None)),
        [package, flag, environment] if flag == "--env" => {
            Ok((package.clone(), Some(environment.clone())))
        }
        _ => bail!("usage: cargo xtask {USAGE}"),
    }
}

/// package 名与 bin 名不一定相同（`kxed-example-full-backend` 的 bin 是 `kxed-full-backend`），
/// 从 cargo metadata 取唯一的 bin target；运行目录是 package 根，示例按相对路径读 `config/`。
pub(crate) fn binary(metadata: &Value, package: &str) -> Result<(PathBuf, PathBuf)> {
    let entry = metadata["packages"]
        .as_array()
        .context("cargo metadata omitted packages")?
        .iter()
        .find(|entry| entry["name"] == package)
        .with_context(|| format!("no workspace package named {package}"))?;
    let bins: Vec<&str> = entry["targets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|target| {
            target["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"))
        })
        .filter_map(|target| target["name"].as_str())
        .collect();
    let [bin] = bins.as_slice() else {
        bail!(
            "{package} must have exactly one bin target, found {}",
            bins.len()
        );
    };
    let manifest = PathBuf::from(
        entry["manifest_path"]
            .as_str()
            .context("cargo metadata omitted manifest_path")?,
    );
    let directory = manifest
        .parent()
        .context("manifest has no directory")?
        .to_path_buf();
    let target = support::metadata_target_directory(metadata)?;
    Ok((target.join("debug").join(bin), directory))
}

#[cfg(test)]
mod tests {
    use super::{binary, parse};
    use serde_json::json;
    use std::path::Path;

    #[test]
    fn the_environment_is_optional_and_other_shapes_are_rejected() {
        let args = |values: &[&str]| {
            values
                .iter()
                .map(|value| (*value).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(parse(&args(&["app"])).unwrap(), ("app".into(), None));
        assert_eq!(
            parse(&args(&["app", "--env", "local"])).unwrap(),
            ("app".into(), Some("local".into()))
        );
        for invalid in [&[][..], &["app", "--env"], &["app", "--profile", "x"]] {
            assert!(parse(&args(invalid)).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn the_single_bin_target_names_the_binary_and_the_package_root_is_the_working_directory() {
        let metadata = json!({
            "target_directory": "/work/target",
            "packages": [{
                "name": "kxed-example-full-backend",
                "manifest_path": "/work/examples/full-backend/Cargo.toml",
                "targets": [{"name": "kxed-full-backend", "kind": ["bin"]}, {"name": "integration", "kind": ["test"]}]
            }, {
                "name": "kxed-core",
                "manifest_path": "/work/crates/core/Cargo.toml",
                "targets": [{"name": "kxed_core", "kind": ["lib"]}]
            }]
        });
        let (path, directory) = binary(&metadata, "kxed-example-full-backend").unwrap();
        assert_eq!(path, Path::new("/work/target/debug/kxed-full-backend"));
        assert_eq!(directory, Path::new("/work/examples/full-backend"));
        let error = binary(&metadata, "kxed-core").unwrap_err().to_string();
        assert!(error.contains("exactly one bin target"), "{error}");
        assert!(binary(&metadata, "missing").is_err());
    }
}
