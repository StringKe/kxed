pub mod jwt;
pub mod process;

use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("xtask is located at tools/xtask")
        .to_path_buf()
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
    println!("+ {}", command_display(command));
    let status = command
        .status()
        .with_context(|| format!("could not run {}", command_display(command)))?;
    if !status.success() {
        bail!("{} returned {status}", command_display(command));
    }
    Ok(())
}

pub fn output(command: &mut Command) -> Result<Output> {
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

pub fn metadata_target_directory(metadata: &Value) -> Result<PathBuf> {
    let directory = metadata["target_directory"]
        .as_str()
        .context("cargo metadata omitted target_directory")?;
    Ok(PathBuf::from(directory))
}

pub fn target_directory(root: &Path) -> Result<PathBuf> {
    metadata_target_directory(&cargo_metadata(root)?)
}

#[cfg(test)]
mod tests {
    use super::metadata_target_directory;
    use serde_json::json;
    use std::path::Path;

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
