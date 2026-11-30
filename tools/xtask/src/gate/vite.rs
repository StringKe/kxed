//! Vite 集成门禁：检查 `vite-plugin` 包与打包产物一致性，验证 `vite plugin --check` 与 `rpc ts --check` 输出，以及运行真实进程 E2E 回归。

use crate::support;
use anyhow::{bail, ensure, Context, Result};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PLUGIN_DIR: &str = "crates/plugins/assets/vite-plugin";
const PLUGIN_DIST: &str = "crates/plugins/assets/vite-plugin/dist";
const EXAMPLE: &str = "kxed-example-web-spa";

pub fn plugin_check() -> Result<()> {
    let root = support::workspace_root();
    let plugin = root.join(PLUGIN_DIR);
    for args in [&["check"][..], &["test"], &["pack"]] {
        support::run(Command::new("vp").current_dir(&plugin).args(args))?;
    }
    super::assets::assets_clean(&root, PLUGIN_DIST)?;
    println!(
        "PASS: vite-plugin check, unit tests, and packed dist/kxed-vite.ts match committed files"
    );
    Ok(())
}

pub fn emit() -> Result<()> {
    let root = support::workspace_root();
    let binary = build_web_spa(&root)?;

    for target in [
        "examples/web-spa/web/kxed-vite.ts",
        "crates/plugins/tests/generated/kxed-vite.ts",
    ] {
        support::run(
            Command::new(&binary)
                .current_dir(&root)
                .args(["vite", "plugin", "--check", target]),
        )?;
    }

    let described = support::output(
        Command::new(&binary)
            .current_dir(&root)
            .args(["rpc", "describe"]),
    )?;
    check_rpc_ts_stdin(
        &root,
        &binary,
        &described.stdout,
        "examples/web-spa/web/src/kxed-rpc.ts",
    )?;
    println!("PASS: vite plugin --check and rpc ts --check match committed files");
    Ok(())
}

pub fn integration() -> Result<()> {
    if !cfg!(unix) {
        bail!("vite-integration requires POSIX SIGTERM semantics");
    }
    let root = support::workspace_root();
    let binary = build_web_spa(&root)?;
    support::run(
        Command::new("vp")
            .current_dir(root.join(PLUGIN_DIR))
            .env("KXED_TEST_VITE_BIN", &binary)
            .args(["test", "run", "--config", "e2e/vite.config.ts"]),
    )?;
    println!("PASS: vite-integration real process E2E against {EXAMPLE}");
    Ok(())
}

fn build_web_spa(root: &Path) -> Result<PathBuf> {
    support::run(
        Command::new("cargo")
            .current_dir(root)
            .args(["build", "--locked", "-p", EXAMPLE]),
    )?;
    Ok(support::target_directory(root)?.join("debug").join(EXAMPLE))
}

fn check_rpc_ts_stdin(root: &Path, binary: &Path, describe_json: &[u8], out: &str) -> Result<()> {
    let mut child = Command::new(binary)
        .current_dir(root)
        .args(["rpc", "ts", "--check", "-", out])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("could not launch {}", binary.display()))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(describe_json)
            .context("writing rpc describe json to rpc ts stdin")?;
    }
    let output = child.wait_with_output()?;
    ensure!(
        output.status.success(),
        "{} rpc ts --check - {out} failed with {}:\n{}",
        binary.display(),
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::gate::steps;

    #[test]
    fn vite_steps_are_registered_in_gate_order() {
        let names: Vec<&str> = steps::all().into_iter().map(|step| step.name).collect();
        let index = |name: &str| {
            names
                .iter()
                .position(|step| *step == name)
                .unwrap_or_else(|| panic!("gate is missing {name}"))
        };
        assert!(index("browser-assets-clean") < index("vite-plugin-check"));
        assert!(index("vite-plugin-check") < index("rpc-targets"));
        assert_eq!(index("rpc-targets") + 1, index("vite-emit"));
        assert_eq!(index("vite-emit") + 1, index("vite-integration"));
        assert!(index("vite-integration") < index("smoke-build"));
    }
}
