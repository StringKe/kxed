use super::{Options, Phase};
use crate::services::{self, Sql, Target, S3};
use crate::support::{self, evidence::Evidence, evidence::StepRecord};
use crate::{fuzz, gate, readme_consumer, reliability};
use std::process::Command;
use std::time::Instant;

/// `compose.yaml` 的 `search` profile，search-engines 轮次连接全部五个引擎。
const SEARCH_ENGINES: [&str; 5] = [
    "meili",
    "typesense",
    "clickhouse",
    "elasticsearch",
    "opensearch",
];

/// 阶段内部失败不打断后续阶段；阶段整体没能开始时记一条 FAIL，说明原因与复现命令。
pub(super) fn run(phase: Phase, options: &Options) -> Vec<StepRecord> {
    let started = Instant::now();
    let records = match phase {
        Phase::Gate => gate::run_recorded(false),
        Phase::Release => gate::run_recorded(true),
        Phase::Bench => Ok(super::bench::run().0),
        Phase::Deploy => Ok(super::deploy::run()),
        Phase::ServicesUp => Ok(services_up(options)),
        Phase::Rounds => services::run_recorded(&targets(options)).map(|mut records| {
            if options.phases.contains(&Phase::ServicesUp) {
                records.extend(docker_steps(services_stop_commands(options)));
            }
            records
        }),
        Phase::Fuzz => fuzz::run_recorded(options.fuzz_seconds),
        Phase::Reliability => Ok(reliability::run_recorded()),
        Phase::ReadmeConsumer => Ok(vec![readme_consumer::recorded()]),
    };
    records.unwrap_or_else(|error| {
        vec![StepRecord::from_outcome(
            phase.name(),
            format!("cargo xtask verify-all --only {}", phase.name()),
            started.elapsed().as_secs_f64(),
            &Err(error),
        )]
    })
}

pub(super) fn targets(options: &Options) -> Vec<Target> {
    let mut targets: Vec<Target> = options.sql.iter().copied().map(Target::Sql).collect();
    targets.extend(options.kv.iter().copied().map(Target::Kv));
    targets.push(Target::S3(S3::Rustfs));
    targets
}

pub(super) fn services_up(options: &Options) -> Vec<StepRecord> {
    docker_steps(services_up_commands(options))
}

fn docker_steps(commands: Vec<(&'static str, Vec<String>)>) -> Vec<StepRecord> {
    commands
        .into_iter()
        .map(|(name, args)| {
            let mut command = Command::new("docker");
            command.current_dir(support::workspace_root()).args(&args);
            let replay = support::command_display(&command);
            let started = Instant::now();
            let outcome = support::run(&mut command).map(|()| Evidence::Pass);
            StepRecord::from_outcome(name, replay, started.elapsed().as_secs_f64(), &outcome)
        })
        .collect()
}

/// 轮次用到的辅助镜像先构建，再启动所选后端与 search-engines 轮次的共享服务；一次性的建库与建桶容器随后运行。
/// task-kv 与拓扑轮次自己重建专用容器，这里不启动。
pub(super) fn services_up_commands(options: &Options) -> Vec<(&'static str, Vec<String>)> {
    let (profiles, services, tidb) = shared_services(options);
    let mut commands = vec![
        (
            "tool images",
            services::IMAGE_BUILD
                .split(' ')
                .map(str::to_owned)
                .skip(1)
                .collect::<Vec<_>>(),
        ),
        (
            "services",
            compose(&profiles, &["up", "--detach", "--wait"], &services),
        ),
        (
            "rustfs bucket",
            compose(
                &["--profile", "storage"],
                &["run", "--rm"],
                &["rustfs-init"],
            ),
        ),
    ];
    if tidb {
        commands.push((
            "tidb databases",
            compose(&["--profile", "tidb"], &["run", "--rm"], &["tidb-init"]),
        ));
    }
    commands
}

/// 轮次结束后停掉 services-up 启动的共享服务（保留数据卷），检索引擎不在定时运行后一直占内存。
pub(super) fn services_stop_commands(options: &Options) -> Vec<(&'static str, Vec<String>)> {
    let (profiles, services, _) = shared_services(options);
    vec![("services stop", compose(&profiles, &["stop"], &services))]
}

fn shared_services(options: &Options) -> (Vec<&'static str>, Vec<&'static str>, bool) {
    let mut profiles = vec!["--profile", "storage", "--profile", "search"];
    let mut services = vec!["pg", "mysql", "redis", "rustfs"];
    services.extend(SEARCH_ENGINES);
    let tidb = options.sql.contains(&Sql::Tidb);
    if tidb {
        profiles.extend(["--profile", "tidb"]);
        services.push("tidb");
    }
    (profiles, services, tidb)
}

fn compose(profiles: &[&str], action: &[&str], services: &[&str]) -> Vec<String> {
    std::iter::once("compose")
        .chain(profiles.iter().copied())
        .chain(action.iter().copied())
        .chain(services.iter().copied())
        .map(str::to_owned)
        .collect()
}
