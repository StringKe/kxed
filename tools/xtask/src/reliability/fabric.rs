//! 活进程超过 32 个时的 fail-closed 证明：33 个完整应用进程要在同一台 Linux 主机的回环上运行。
//! Linux 主机直接运行；其他主机经 `KXED_BENCH_DOCKER_IMAGE` 指向的本地 Linux 镜像（与 docker 放置同一个变量）在容器里构建并运行，缺变量记 UNKNOWN。

use super::resident::{build, forward, run_release};
use crate::support::{self, evidence::Evidence};
use anyhow::{Result, bail};
use std::process::{Command, Stdio};

const PASS_LINE: &str = "OVER_LIMIT PASS";
const IMAGE_VARIABLE: &str = "KXED_BENCH_DOCKER_IMAGE";
/// 容器内构建产物与 cargo 缓存各用一个 named volume，不碰本机 `target/`。
const TARGET_VOLUME: &str = "kxed-fabric-over-limit-target";
const CARGO_VOLUME: &str = "kxed-fabric-over-limit-cargo";
const BINARIES: [&str; 2] = ["kxed-fabric-orchestrator", "kxed-resident-node"];

pub fn evidence() -> Result<Evidence> {
    if cfg!(target_os = "linux") {
        build(&BINARIES)?;
        let (success, output) = run_release("kxed-fabric-orchestrator", &["over-limit"], &[])?;
        return over_limit_evidence(success, &output);
    }
    let Ok(image) = std::env::var(IMAGE_VARIABLE) else {
        return Ok(Evidence::Unknown(format!(
            "33 processes need a Linux host; set {IMAGE_VARIABLE} to a local Linux image with rustup to run them in a container"
        )));
    };
    support::require_images(&[(image.as_str(), "benchmark/docs/BENCH.md section 3.10")])?;
    let root = support::workspace_root();
    let mut build_container = Command::new("docker");
    build_container.args(build_args(&image, &root.display().to_string()));
    support::run(&mut build_container)?;
    let mut run_container = Command::new("docker");
    run_container.args(run_args(&image)).stdout(Stdio::piped());
    let mut child = run_container.spawn()?;
    let (success, output) = forward(&mut child, "kxed-fabric-orchestrator")?;
    over_limit_evidence(success, &output)
}

fn build_args(image: &str, root: &str) -> Vec<String> {
    let script = "mkdir -p /cargo/rustup/downloads /cargo/rustup/tmp && exec cargo \"$@\"";
    let mut args: Vec<String> = [
        "run",
        "--rm",
        "-v",
        &format!("{root}:/src"),
        "-v",
        &format!("{TARGET_VOLUME}:/target"),
        "-v",
        &format!("{CARGO_VOLUME}:/cargo"),
        "-w",
        "/src",
        "-e",
        "CARGO_TARGET_DIR=/target",
        "-e",
        "CARGO_HOME=/cargo",
        "-e",
        "RUSTUP_HOME=/cargo/rustup",
        image,
        "sh",
        "-c",
        script,
        "sh",
        "build",
        "--locked",
        "--release",
        "-p",
        "kxed-bench",
    ]
    .map(str::to_owned)
    .into();
    for binary in BINARIES {
        args.extend(["--bin".to_owned(), binary.to_owned()]);
    }
    args
}

/// 容器不限核：33 个进程共用整台 VM 的 CPU，场景只证明功能，不测性能。
fn run_args(image: &str) -> Vec<String> {
    [
        "run",
        "--rm",
        "-v",
        &format!("{TARGET_VOLUME}:/target:ro"),
        "-e",
        "MALLOC_ARENA_MAX=2",
        image,
        "/target/release/kxed-fabric-orchestrator",
        "over-limit",
    ]
    .map(str::to_owned)
    .into()
}

pub(super) fn over_limit_evidence(success: bool, output: &str) -> Result<Evidence> {
    if !success {
        bail!("kxed-fabric-orchestrator over-limit exited with a failure");
    }
    if !output.lines().any(|line| line.trim() == PASS_LINE) {
        bail!("kxed-fabric-orchestrator over-limit exited without {PASS_LINE}");
    }
    Ok(Evidence::Pass)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_clean_exit_with_the_pass_line_counts_as_pass() {
        assert_eq!(
            over_limit_evidence(true, "OL0\nOVER_LIMIT PASS\n").unwrap(),
            Evidence::Pass
        );
        assert!(over_limit_evidence(true, "OL0\n").is_err());
        assert!(over_limit_evidence(false, "OVER_LIMIT PASS\n").is_err());
    }

    #[test]
    fn the_container_runs_the_scenario_from_the_read_only_build_volume() {
        let args = run_args("linux:local");
        assert!(args.contains(&format!("{TARGET_VOLUME}:/target:ro")));
        assert!(!args.iter().any(|arg| arg.starts_with("--cpu")));
        assert_eq!(
            &args[args.len() - 2..],
            ["/target/release/kxed-fabric-orchestrator", "over-limit"]
        );
        let build = build_args("linux:local", "/repo");
        assert!(build.contains(&"/repo:/src".to_owned()));
        assert!(
            build
                .windows(2)
                .any(|pair| pair == ["--bin", "kxed-resident-node"])
        );
    }
}
