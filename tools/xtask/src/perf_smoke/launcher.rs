//! 冒烟的运行位置：默认在本机直接跑 release binary；`--one-vcpu` 在限 1 个 CPU 的 Linux 容器里构建并运行同一组测量，用来拦只在 AWS 1 vCPU 上出现、本机多核比值看不到的那一级回退（`benchmark/docs/BENCH.md` 第 3.10 节）。

use crate::support;
use anyhow::{Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const USAGE: &str = "perf-smoke [--one-vcpu | --icount [--tree <dir>] [--runs <n>] [--only <S3/kxed,..>] [--profile <S3/kxed>]]";
/// 容器镜像沿用 docker 放置的变量，镜像须带 `rust-toolchain.toml` 固定的 rustc。
const IMAGE_VARIABLE: &str = "KXED_BENCH_DOCKER_IMAGE";
/// 测量容器独占的 CPU；构建容器不限核，构建与测量串行，不互相争用。
const MEASURE_CPUSET: &str = "1";
/// 并行跑几个检出时各给一个不同的核；缺省就是 `MEASURE_CPUSET`。
const CPUSET_VARIABLE: &str = "KXED_PERF_CPUSET";
const CARGO_VOLUME: &str = "kxed-perf-smoke-cargo:/cargo";
const BINARIES: [&str; 2] = ["kxed-gates", "kxed-surfaces"];

#[derive(Debug, PartialEq)]
pub(super) enum Launcher {
    Host { release: PathBuf },
    OneVcpu { image: String, root: PathBuf },
}

#[derive(Debug, PartialEq)]
pub(super) enum Mode {
    Host,
    OneVcpu,
}

pub(super) fn parse(args: &[String]) -> Result<Mode> {
    match args {
        [] => Ok(Mode::Host),
        [flag] if flag == "--one-vcpu" => Ok(Mode::OneVcpu),
        _ => bail!("usage: cargo xtask {USAGE}"),
    }
}

impl Launcher {
    /// 构建两个 bench binary 并返回运行它们的位置；容器模式先确认镜像在本地。
    pub(super) fn prepare(mode: &Mode) -> Result<Self> {
        let root = support::workspace_root();
        let build = build_args();
        match mode {
            Mode::Host => {
                support::run(Command::new("cargo").current_dir(&root).args(&build))?;
                let release = support::target_directory(&root)?.join("release");
                Ok(Self::Host { release })
            }
            Mode::OneVcpu => {
                let Ok(image) = std::env::var(IMAGE_VARIABLE) else {
                    bail!(
                        "--one-vcpu needs {IMAGE_VARIABLE}: a local Linux image with rustup and the rustc pinned in rust-toolchain.toml"
                    );
                };
                support::require_images(&[(
                    image.as_str(),
                    "benchmark/docs/BENCH.md section 3.10",
                )])?;
                let program = cargo_program(&build);
                let build_container =
                    docker_args(&image, &root, &target_volume(&root), false, &[], &program);
                support::run(Command::new("docker").args(build_container))?;
                Ok(Self::OneVcpu { image, root })
            }
        }
    }

    /// 环境变量在容器模式下经 `docker run -e` 传入；本机的 `KXED_BENCH_BASELINE*` 不进容器，本机模式显式清除。
    pub(super) fn command(
        &self,
        binary: &str,
        args: &[String],
        envs: &[(&str, &str)],
        removed: &[&str],
    ) -> Command {
        match self {
            Self::Host { release } => {
                let mut command = Command::new(release.join(binary));
                command.current_dir(support::workspace_root()).args(args);
                for variable in removed {
                    command.env_remove(variable);
                }
                command.envs(envs.iter().copied());
                command
            }
            Self::OneVcpu { image, root } => {
                let mut program = vec![format!("/target/release/{binary}")];
                program.extend(args.iter().cloned());
                let mut command = Command::new("docker");
                command.args(docker_args(
                    image,
                    root,
                    &target_volume(root),
                    true,
                    envs,
                    &program,
                ));
                command
            }
        }
    }
}

/// macOS 主机的构建产物不能进 Linux 容器，容器内构建到 volume，不碰本机 `target/`。
/// volume 按检出目录名区分：并行测量的检出若共用 volume，一个检出的构建会在另一个检出测量中途重链 binary。
pub(super) fn target_volume(root: &Path) -> String {
    let slug: String = root
        .file_name()
        .map_or_else(|| "root".into(), |name| name.to_string_lossy())
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    format!("kxed-perf-smoke-target-{slug}:/target")
}

/// 新建的 cargo volume 里没有 rustup 的下载目录，首次安装工具链会失败，先建出来。
pub(super) fn cargo_program(cargo_args: &[String]) -> Vec<String> {
    let script = "mkdir -p /cargo/rustup/downloads /cargo/rustup/tmp && exec cargo \"$@\"";
    let mut program: Vec<String> = ["sh", "-c", script, "sh"].map(str::to_owned).into();
    program.extend(cargo_args.iter().cloned());
    program
}

fn build_args() -> Vec<String> {
    let mut args: Vec<String> = ["build", "--locked", "--release", "-p", "kxed-bench"]
        .map(str::to_owned)
        .into();
    for binary in BINARIES {
        args.extend(["--bin".to_owned(), binary.to_owned()]);
    }
    args
}

/// `target_volume` 每个检出各用一个，锚点检出的构建产物不会互相覆盖。
pub(super) fn docker_args(
    image: &str,
    root: &Path,
    target_volume: &str,
    one_vcpu: bool,
    envs: &[(&str, &str)],
    program: &[String],
) -> Vec<String> {
    let mut args: Vec<String> = ["run", "--rm"].map(str::to_owned).into();
    if one_vcpu {
        let cpuset = std::env::var(CPUSET_VARIABLE).unwrap_or_else(|_| MEASURE_CPUSET.to_owned());
        args.extend(["--cpus", "1", "--cpuset-cpus", cpuset.as_str()].map(str::to_owned));
    }
    let mounts = [
        format!("{}:/src", root.display()),
        target_volume.to_owned(),
        CARGO_VOLUME.to_owned(),
    ];
    for mount in mounts {
        args.extend(["-v".to_owned(), mount]);
    }
    let workspace = [
        "-w",
        "/src",
        "-e",
        "CARGO_TARGET_DIR=/target",
        "-e",
        "CARGO_HOME=/cargo",
        "-e",
        "RUSTUP_HOME=/cargo/rustup",
    ];
    args.extend(workspace.map(str::to_owned));
    for (name, value) in envs {
        args.extend(["-e".to_owned(), format!("{name}={value}")]);
    }
    args.push(image.to_owned());
    args.extend(program.iter().cloned());
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn no_arguments_measure_on_the_host_and_one_vcpu_selects_the_container() {
        assert_eq!(parse(&[]).unwrap(), Mode::Host);
        assert_eq!(parse(&strings(&["--one-vcpu"])).unwrap(), Mode::OneVcpu);
    }

    #[test]
    fn unknown_or_repeated_flags_are_rejected_with_the_usage() {
        let rejected: [&[&str]; 4] = [
            &["--cpus"],
            &["--one-vcpu", "--one-vcpu"],
            &["--one-vcpu", "1"],
            &["one-vcpu"],
        ];
        for args in rejected {
            let error = parse(&strings(args)).unwrap_err().to_string();
            assert!(error.contains(USAGE), "{args:?}: {error}");
        }
    }

    #[test]
    fn the_measuring_container_is_pinned_to_one_cpu_and_receives_the_environment_with_docker_e() {
        let program = strings(&["/target/release/kxed-surfaces", "S3"]);
        let envs = [("KXED_BENCH_SURFACES_N", "1")];
        let volume = target_volume(Path::new("/repo"));
        let args = docker_args(
            "bench:local",
            Path::new("/repo"),
            &volume,
            true,
            &envs,
            &program,
        );
        let expected = strings(&[
            "run",
            "--rm",
            "--cpus",
            "1",
            "--cpuset-cpus",
            "1",
            "-v",
            "/repo:/src",
            "-v",
            "kxed-perf-smoke-target-repo:/target",
            "-v",
            CARGO_VOLUME,
            "-w",
            "/src",
            "-e",
            "CARGO_TARGET_DIR=/target",
            "-e",
            "CARGO_HOME=/cargo",
            "-e",
            "RUSTUP_HOME=/cargo/rustup",
            "-e",
            "KXED_BENCH_SURFACES_N=1",
            "bench:local",
            "/target/release/kxed-surfaces",
            "S3",
        ]);
        assert_eq!(args, expected);
    }

    #[test]
    fn the_build_container_uses_every_cpu() {
        let program = strings(&["cargo"]);
        let args = docker_args(
            "bench:local",
            Path::new("/repo"),
            &target_volume(Path::new("/repo")),
            false,
            &[],
            &program,
        );
        assert!(!args.iter().any(|arg| arg.starts_with("--cpu")), "{args:?}");
        assert_eq!(args.last().map(String::as_str), Some("cargo"));
    }

    #[test]
    fn each_checkout_builds_into_its_own_volume() {
        let main = target_volume(Path::new("/code/kxed"));
        let worktree = target_volume(Path::new("/code/kxed/.claude/worktrees/s4.anchor"));
        assert_eq!(main, "kxed-perf-smoke-target-kxed:/target");
        assert_eq!(worktree, "kxed-perf-smoke-target-s4-anchor:/target");
    }

    #[test]
    fn the_container_build_and_the_host_build_produce_the_same_binaries() {
        let args = build_args();
        let package = strings(&["build", "--locked", "--release", "-p", "kxed-bench"]);
        assert_eq!(&args[..5], &package[..]);
        let binaries = strings(&["--bin", "kxed-gates", "--bin", "kxed-surfaces"]);
        assert_eq!(&args[5..], &binaries[..]);
    }
}
