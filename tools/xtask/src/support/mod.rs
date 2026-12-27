pub mod config_layer;
pub mod derived_lock;
pub mod evidence;
pub mod freeze;
pub mod idempotent;
pub mod jwt;
pub mod ports;
pub mod privileged;
pub mod process;
pub mod rate_limit;
pub mod registry;
pub mod smoke_ports;
pub mod toolchain;

use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;

pub fn workspace_root() -> PathBuf {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let cwd = std::env::current_dir().expect("read xtask working directory");
        for dir in cwd.ancestors() {
            if dir.join("Cargo.toml").is_file() && dir.join("tools/xtask/Cargo.toml").is_file() {
                return dir.to_path_buf();
            }
            if dir.join(".git").exists() {
                break;
            }
        }
        eprintln!(
            "FAIL: 在 {} 所属的检出目录内找不到 kxed 工作区，请在仓库内运行 xtask。",
            cwd.display()
        );
        std::process::exit(1)
    })
    .clone()
}

pub fn command_display(command: &Command) -> String {
    let mut values = vec![command.get_program().to_string_lossy().into_owned()];
    values.extend(
        command
            .get_args()
            .map(|value| value.to_string_lossy().into_owned()),
    );
    values.join(" ")
}

pub fn run(command: &mut Command) -> Result<()> {
    toolchain::prepend_toolchain_bin(command);
    println!("+ {}", command_display(command));
    let started = std::time::Instant::now();
    let status = command
        .status()
        .with_context(|| format!("could not run {}", command_display(command)))?;
    println!(
        "= {:.1}s {}",
        started.elapsed().as_secs_f64(),
        command_display(command)
    );
    if !status.success() {
        bail!("{} returned {status}", command_display(command));
    }
    Ok(())
}

pub fn output(command: &mut Command) -> Result<Output> {
    toolchain::prepend_toolchain_bin(command);
    println!("+ {}", command_display(command));
    let output = command
        .output()
        .with_context(|| format!("could not run {}", command_display(command)))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "{} returned {}: {stderr}",
            command_display(command),
            output.status
        );
    }
    Ok(output)
}

pub fn random_hex(bytes: usize) -> Result<String> {
    let mut buffer = vec![0; bytes];
    getrandom::fill(&mut buffer).map_err(|_| anyhow::anyhow!("system randomness unavailable"))?;
    Ok(buffer.iter().map(|byte| format!("{byte:02x}")).collect())
}

const MAX_FAILURE_LOG_BYTES: u64 = 1_048_576;

/// 失败原因通常在日志末尾，所以超限时保留尾部并标明截断。
pub fn failure_log_tail(path: &Path) -> String {
    let read = || -> std::io::Result<(Vec<u8>, bool)> {
        let mut file = File::open(path)?;
        let length = file.metadata()?.len();
        let truncated = length > MAX_FAILURE_LOG_BYTES;
        if truncated {
            file.seek(SeekFrom::Start(length - MAX_FAILURE_LOG_BYTES))?;
        }
        let mut bytes = Vec::new();
        file.take(MAX_FAILURE_LOG_BYTES).read_to_end(&mut bytes)?;
        Ok((bytes, truncated))
    };
    match read() {
        Ok((bytes, truncated)) => {
            let text = String::from_utf8_lossy(&bytes);
            if truncated {
                format!("process log truncated; showing the last 1 MiB\n{text}")
            } else {
                text.into_owned()
            }
        }
        Err(error) => format!("could not read process log {}: {error}", path.display()),
    }
}

pub fn cargo_metadata(root: &Path) -> Result<Value> {
    let output = output(Command::new("cargo").current_dir(root).args([
        "metadata",
        "--locked",
        "--no-deps",
        "--format-version",
        "1",
    ]))?;
    serde_json::from_slice(&output.stdout).context("invalid cargo metadata")
}

/// 含依赖与全部 feature 的解析结果；`manifest` 选根以外的独立 workspace（如 `fuzz/Cargo.toml`）。
pub fn metadata(root: &Path, manifest: Option<&str>) -> Result<Value> {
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
    eprintln!("+ {}", command_display(&command));
    let output = command
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| format!("could not run {}", command_display(&command)))?;
    if !output.status.success() {
        bail!("{} returned {}", command_display(&command), output.status);
    }
    serde_json::from_slice(&output.stdout).context("invalid cargo metadata")
}

/// 本地构建的辅助镜像缺失时，用到它的用例会在中途失败，开跑前一次报出全部缺失项与构建命令。
pub fn require_images(images: &[(&str, &str)]) -> Result<()> {
    let mut missing = Vec::new();
    for (image, build) in images {
        let present = Command::new("docker")
            .args(["image", "inspect", image])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !present {
            missing.push(format!("{image} (build it with `{build}`)"));
        }
    }
    if !missing.is_empty() {
        bail!("missing docker images: {}", missing.join(", "));
    }
    Ok(())
}

pub fn metadata_target_directory(metadata: &Value) -> Result<PathBuf> {
    let directory = metadata["target_directory"]
        .as_str()
        .context("cargo metadata omitted target_directory")?;
    Ok(PathBuf::from(directory))
}

pub fn target_directory(root: &Path) -> Result<PathBuf> {
    metadata_target_directory(&cargo_metadata(root)?)
}

pub fn build_debug_binary(package: &str) -> Result<PathBuf> {
    build_debug_binary_in(&workspace_root(), package)
}

pub fn build_debug_binary_in(root: &Path, package: &str) -> Result<PathBuf> {
    run(Command::new("cargo")
        .current_dir(root)
        .args(["build", "--locked", "-p", package]))?;
    Ok(target_directory(root)?.join("debug").join(package))
}

pub fn log_files(directory: &Path) -> Vec<PathBuf> {
    let mut logs: Vec<PathBuf> = std::fs::read_dir(directory)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|path| path.extension().is_some_and(|extension| extension == "log"))
                .collect()
        })
        .unwrap_or_default();
    logs.sort();
    logs
}

pub fn metric_optional(text: &str, name: &str) -> Result<Option<f64>> {
    match text
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(' '))
    {
        Some(value) => {
            Ok(Some(value.trim().parse().with_context(|| {
                format!("metric {name} is not a number")
            })?))
        }
        None => Ok(None),
    }
}

pub fn metric_value(text: &str, name: &str) -> Result<f64> {
    metric_optional(text, name)?.with_context(|| format!("metric {name} is absent"))
}

/// 仓库外的独立 workspace 运行次数少、每次接近全量构建，incremental 缓存只占磁盘不提速。
pub fn standalone_cargo(directory: &Path, target: &Path) -> Command {
    let mut command = Command::new("cargo");
    command
        .current_dir(directory)
        .env("CARGO_TARGET_DIR", target)
        .env("CARGO_INCREMENTAL", "0");
    command
}

#[cfg(test)]
pub fn env_of<'a>(command: &'a Command, name: &str) -> Option<&'a std::ffi::OsStr> {
    command
        .get_envs()
        .find(|(key, _)| *key == name)
        .and_then(|(_, value)| value)
}

#[cfg(test)]
mod tests {
    use super::{env_of, failure_log_tail, metadata_target_directory, standalone_cargo};
    use serde_json::json;
    use std::path::Path;

    #[test]
    fn standalone_workspaces_build_without_incremental_into_their_own_target() {
        let command = standalone_cargo(Path::new("/work/guide"), Path::new("/work/target/g"));
        assert_eq!(command.get_program(), "cargo");
        assert_eq!(command.get_current_dir(), Some(Path::new("/work/guide")));
        assert_eq!(env_of(&command, "CARGO_INCREMENTAL"), Some("0".as_ref()));
        assert_eq!(
            env_of(&command, "CARGO_TARGET_DIR"),
            Some("/work/target/g".as_ref())
        );
    }

    #[test]
    fn an_oversized_failure_log_keeps_the_tail_and_says_it_was_truncated() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut content = "startup-line\n".to_string();
        content.push_str(&"x".repeat(1_048_576));
        content.push_str("\nfinal-failure-line\n");
        std::fs::write(file.path(), content).unwrap();
        let output = failure_log_tail(file.path());
        assert!(
            output.starts_with("process log truncated"),
            "{}",
            &output[..80]
        );
        assert!(output.ends_with("final-failure-line\n"));
        assert!(!output.contains("startup-line"));
    }

    #[test]
    fn target_directory_comes_from_cargo_metadata_and_is_required() {
        let metadata = json!({"target_directory": "/work/target"});
        assert_eq!(
            metadata_target_directory(&metadata).unwrap(),
            Path::new("/work/target")
        );
        let error = metadata_target_directory(&json!({"packages": []})).unwrap_err();
        assert!(error.to_string().contains("target_directory"), "{error:#}");
    }
}
