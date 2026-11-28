mod backend;
mod plan;

use super::load_secrets;
use super::rounds::environment;
use crate::support::{self, evidence::Verdict};
use anyhow::{bail, Context, Result};
use backend::Backend;
use std::fs;
use std::process::Command;
use std::time::Instant;

pub(super) const USAGE: &str =
    "services floor --backend <pg|mysql|tidb|redis|valkey|meili|typesense|clickhouse|es|opensearch> --version <tag> [--only <round>]";
/// 与共享的 `kxed-test` 项目隔离：容器、网络与数据卷都在这个项目名下，`down --volumes` 只清自己。
const PROJECT: &str = "kxed-floor";

#[derive(Debug, PartialEq)]
pub(super) struct Floor {
    pub(super) backend: Backend,
    pub(super) version: String,
    pub(super) only: Option<String>,
}

impl Floor {
    pub(super) fn parse(args: impl IntoIterator<Item = String>) -> Result<Self> {
        let (mut backend, mut version, mut only) = (None, None, None);
        let mut args = args.into_iter();
        while let Some(flag) = args.next() {
            let slot = match flag.as_str() {
                "--backend" => &mut backend,
                "--version" => &mut version,
                "--only" => &mut only,
                other => bail!("unknown option {other}; usage: cargo xtask {USAGE}"),
            };
            let Some(value) = args.next() else {
                bail!("{flag} requires a value");
            };
            if slot.replace(value).is_some() {
                bail!("{flag} given more than once");
            }
        }
        let (Some(backend), Some(version)) = (backend, version) else {
            bail!("usage: cargo xtask {USAGE}");
        };
        let floor = Self {
            backend: Backend::parse(&backend)?,
            version,
            only,
        };
        floor.rounds()?;
        Ok(floor)
    }
}

pub(super) fn run(args: Vec<String>) -> Result<()> {
    let floor = Floor::parse(args)?;
    let secrets = load_secrets()?;
    let root = support::workspace_root();
    let spec = floor.backend.spec();
    let override_file = root.join("target/services-floor").join("override.yaml");
    fs::create_dir_all(override_file.parent().context("override directory")?)?;
    fs::write(&override_file, plan::override_yaml(&floor.backend))?;
    let profile = if spec.profile.is_empty() {
        vec![]
    } else {
        vec!["--profile", spec.profile]
    };
    let compose = |args: &[&str]| {
        let mut command = Command::new("docker");
        command
            .current_dir(&root)
            .args(["compose", "-p", PROJECT, "-f", "compose.yaml", "-f"])
            .arg(&override_file)
            .args(&profile)
            .args(args)
            .env(spec.tag_variable, &floor.version);
        command
    };
    let started = Instant::now();
    let _ = support::run(&mut compose(&["down", "--volumes", "--remove-orphans"]));
    let mut up = vec![
        "up",
        "--detach",
        "--wait",
        "--force-recreate",
        "--renew-anon-volumes",
    ];
    // 第一个服务是被测后端；其后的是建库后就退出的一次性服务，`up --wait` 会把它的退出当成失败，改用 `run`。
    let (server, init) = spec
        .services
        .split_first()
        .context("backend has no service")?;
    up.push(server);
    let mut outcome = support::run(&mut compose(&up));
    // compose 里的 Typesense 没有 healthcheck，`--wait` 在进程刚起时就返回，写入会先收到 503。
    if outcome.is_ok() && floor.backend == Backend::Typesense {
        let health = format!("http://127.0.0.1:{}/health", spec.ports.1);
        outcome = support::run(Command::new("curl").args([
            "-fsS",
            "--retry",
            "60",
            "--retry-delay",
            "1",
            "--retry-all-errors",
            &health,
        ]));
    }
    for service in init {
        if outcome.is_ok() {
            outcome = support::run(&mut compose(&["run", "--rm", service]));
        }
    }
    if outcome.is_ok() {
        let env = plan::environment(&floor.backend, environment(spec.target, &secrets));
        for step in floor.steps()? {
            let mut command = Command::new(step.program);
            command
                .current_dir(&root)
                .args(&step.args)
                .envs(env.iter().map(|(key, value)| (*key, value.as_str())));
            outcome = support::run(&mut command);
            if outcome.is_err() {
                break;
            }
        }
    }
    let _ = support::run(&mut compose(&["down", "--volumes", "--remove-orphans"]));
    let verdict = if outcome.is_ok() {
        Verdict::Pass
    } else {
        Verdict::Fail
    };
    println!(
        "{} floor {} {} {:.1}s",
        verdict.label(),
        floor.backend.label(),
        floor.version,
        started.elapsed().as_secs_f64()
    );
    outcome
}

impl Floor {
    /// 没有 `--only` 时跑该后端的全部基础轮次；SQL 后端的 Task 轮次已排除要控制容器的用例。
    fn rounds(&self) -> Result<Vec<&'static str>> {
        let all = self.backend.spec().rounds;
        let Some(only) = &self.only else {
            return Ok(all.to_vec());
        };
        match all.iter().find(|round| *round == only) {
            Some(round) => Ok(vec![*round]),
            None => bail!(
                "round {only} is not a floor round of {}; choose one of: {}",
                self.backend.label(),
                all.join(", ")
            ),
        }
    }
}

#[cfg(test)]
mod tests;
