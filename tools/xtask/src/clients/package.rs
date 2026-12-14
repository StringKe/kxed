//! `tauri` 与 `webview` 多端打包与签名命令脚手架。

use crate::clients::{hardened, preflight};
use crate::support;
use anyhow::{bail, Result};
use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageCommandPlan {
    pub program: String,
    pub args: Vec<String>,
    pub workdir: String,
}

pub fn run_tauri(args: &[&str]) -> Result<()> {
    let dry_run = args.contains(&"--dry-run");
    let action = args.first().copied().unwrap_or("");
    let plan = match action {
        "package" => tauri_package_plan(),
        "sign" => tauri_sign_plan(),
        _ => bail!("usage: cargo xtask clients tauri <package|sign> [--dry-run]"),
    };
    execute_plan(&plan, dry_run)
}

pub fn run_webview(args: &[&str]) -> Result<()> {
    let dry_run = args.contains(&"--dry-run");
    let action = args.first().copied().unwrap_or("");
    let plan = match action {
        "package" => webview_package_plan(),
        "sign" => webview_sign_plan(),
        _ => bail!("usage: cargo xtask clients webview <package|sign> [--dry-run]"),
    };
    execute_plan(&plan, dry_run)
}

pub fn tauri_package_plan() -> Vec<PackageCommandPlan> {
    vec![PackageCommandPlan {
        program: "cargo".to_owned(),
        args: vec![
            "build".to_owned(),
            "--locked".to_owned(),
            "--release".to_owned(),
            "-p".to_owned(),
            "kxed-tauri".to_owned(),
        ],
        workdir: "clients".to_owned(),
    }]
}

pub fn tauri_sign_plan() -> Vec<PackageCommandPlan> {
    vec![PackageCommandPlan {
        program: "codesign".to_owned(),
        args: vec![
            "--force".to_owned(),
            "--options".to_owned(),
            "runtime".to_owned(),
            "--verify".to_owned(),
            "--strict".to_owned(),
        ],
        workdir: "clients/target/release".to_owned(),
    }]
}

pub fn webview_package_plan() -> Vec<PackageCommandPlan> {
    vec![
        PackageCommandPlan {
            program: "cargo".to_owned(),
            args: vec![
                "build".to_owned(),
                "--locked".to_owned(),
                "--release".to_owned(),
                "-p".to_owned(),
                "kxed-webview".to_owned(),
            ],
            workdir: "clients".to_owned(),
        },
        PackageCommandPlan {
            program: "swift".to_owned(),
            args: vec![
                "build".to_owned(),
                "--package-path".to_owned(),
                "clients/webview/ios".to_owned(),
            ],
            workdir: ".".to_owned(),
        },
    ]
}

pub fn webview_sign_plan() -> Vec<PackageCommandPlan> {
    vec![PackageCommandPlan {
        program: "codesign".to_owned(),
        args: vec![
            "--force".to_owned(),
            "--options".to_owned(),
            "runtime".to_owned(),
            "-s".to_owned(),
            "-".to_owned(),
        ],
        workdir: "clients/target/release".to_owned(),
    }]
}

fn execute_plan(plan: &[PackageCommandPlan], dry_run: bool) -> Result<()> {
    let root = support::workspace_root();
    let dist_web = root.join("dist/web");
    if dist_web.is_dir() {
        preflight::validate_native_assets_dir(&dist_web)?;
    }
    if dry_run {
        for step in plan {
            println!(
                "DRY-RUN ({}): {} {}",
                step.workdir,
                step.program,
                step.args.join(" ")
            );
        }
        return Ok(());
    }
    for step in plan {
        let dir = root.join(&step.workdir);
        if !dir.is_dir() {
            std::fs::create_dir_all(&dir)?;
        }
        support::run(
            Command::new(&step.program)
                .current_dir(&dir)
                .args(&step.args),
        )?;
    }
    let release_bin = root.join("clients/target/release");
    if release_bin.is_dir() {
        let _ = hardened::prepare(&release_bin, &[]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_and_sign_plans_cover_tauri_and_webview() {
        let tauri = tauri_package_plan();
        assert_eq!(tauri[0].program, "cargo");
        assert!(tauri[0].args.contains(&"kxed-tauri".to_owned()));

        let wv = webview_package_plan();
        assert!(wv[0].args.contains(&"kxed-webview".to_owned()));
        assert_eq!(wv[1].program, "swift");

        let sign = webview_sign_plan();
        assert!(sign[0].args.contains(&"runtime".to_owned()));
    }
}
