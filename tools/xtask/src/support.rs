use anyhow::{bail, Context, Result};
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
