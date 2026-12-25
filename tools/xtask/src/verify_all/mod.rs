//! 发布前与定时运行的收尾入口：gate、release、本机 bench、部署 smoke、测试服务、真实库轮次、fuzz、可靠性场景与 README consumer 依次各跑一遍，不在首个失败处停止。
//! 运行中的记录在 `target/verify-all/`，每个阶段结束后即更新，中断时已完成阶段的结论留在那里，全部阶段结束后按 revision 写进本机被 git 忽略的 `docs/verification/`；有 FAIL 或 UNKNOWN 时以非零退出。

mod bench;
mod deploy;
mod phases;
mod record;
#[cfg(test)]
mod record_tests;
#[cfg(test)]
mod tests;

use crate::services::{Kv, Sql};
use crate::support::{self, evidence::StepRecord, evidence::Verdict};
use anyhow::{Context, Result, bail};
use std::fs::File;
use std::process::Command;
use std::time::Instant;

pub const USAGE: &str = "verify-all [--only <phase>] [--skip <phase>]... [--sql pg,mysql,tidb] [--kv redis,valkey] [--fuzz-seconds <n>] [--allow-dirty]";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Gate,
    Release,
    Bench,
    Deploy,
    ServicesUp,
    Rounds,
    Fuzz,
    Reliability,
    ReadmeConsumer,
}

impl Phase {
    pub const ALL: [Self; 9] = [
        Self::Gate,
        Self::Release,
        Self::Bench,
        Self::Deploy,
        Self::ServicesUp,
        Self::Rounds,
        Self::Fuzz,
        Self::Reliability,
        Self::ReadmeConsumer,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Gate => "gate",
            Self::Release => "release",
            Self::Bench => "bench",
            Self::Deploy => "deploy",
            Self::ServicesUp => "services-up",
            Self::Rounds => "rounds",
            Self::Fuzz => "fuzz",
            Self::Reliability => "reliability",
            Self::ReadmeConsumer => "readme-consumer",
        }
    }

    fn parse(value: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|phase| phase.name() == value)
            .with_context(|| {
                let names: Vec<_> = Self::ALL.iter().map(|phase| phase.name()).collect();
                format!("unknown phase {value}; choose one of: {}", names.join(", "))
            })
    }
}

#[derive(Debug, PartialEq)]
pub struct Options {
    pub phases: Vec<Phase>,
    pub sql: Vec<Sql>,
    pub kv: Vec<Kv>,
    pub fuzz_seconds: u64,
    pub allow_dirty: bool,
    pub args: Vec<String>,
}

impl Options {
    pub fn parse(args: &[String]) -> Result<Self> {
        let mut only = None;
        let mut skipped = Vec::new();
        let mut options = Self {
            phases: Vec::new(),
            sql: vec![Sql::Pg, Sql::Mysql, Sql::Tidb],
            kv: vec![Kv::Redis, Kv::Valkey],
            fuzz_seconds: crate::fuzz::DEFAULT_SECONDS,
            allow_dirty: false,
            args: args.to_vec(),
        };
        let mut iter = args.iter();
        while let Some(flag) = iter.next() {
            if flag == "--allow-dirty" {
                options.allow_dirty = true;
                continue;
            }
            let value = iter
                .next()
                .with_context(|| format!("{flag} requires a value; usage: cargo xtask {USAGE}"))?;
            match flag.as_str() {
                "--only" if only.is_none() => only = Some(Phase::parse(value)?),
                "--skip" => skipped.push(Phase::parse(value)?),
                "--sql" => options.sql = list(value, Sql::parse)?,
                "--kv" => options.kv = list(value, Kv::parse)?,
                "--fuzz-seconds" => {
                    options.fuzz_seconds = value
                        .parse()
                        .ok()
                        .filter(|seconds| *seconds > 0)
                        .with_context(|| {
                            format!("--fuzz-seconds must be a positive integer, got {value}")
                        })?
                }
                _ => bail!("unknown or repeated option {flag}; usage: cargo xtask {USAGE}"),
            }
        }
        if only.is_some() && !skipped.is_empty() {
            bail!("--only and --skip cannot be combined");
        }
        options.phases = Phase::ALL
            .into_iter()
            .filter(|phase| only.is_none_or(|only| only == *phase) && !skipped.contains(phase))
            .collect();
        if options.phases.is_empty() {
            bail!("every phase was skipped");
        }
        Ok(options)
    }
}

fn list<T: PartialEq>(value: &str, parse: fn(&str) -> Result<T>) -> Result<Vec<T>> {
    let mut items = Vec::new();
    for item in value.split(',').map(str::trim) {
        let item = parse(item)?;
        if !items.contains(&item) {
            items.push(item);
        }
    }
    Ok(items)
}

pub fn run(args: Vec<String>) -> Result<()> {
    let options = Options::parse(&args)?;
    let root = support::workspace_root();
    std::fs::create_dir_all(root.join("target"))?;
    let lock = File::create(root.join("target/verify-all.lock"))?;
    lock.try_lock()
        .map_err(|_| anyhow::anyhow!("another verify-all holds target/verify-all.lock"))?;
    let status = git(&["status", "--porcelain"])?;
    require_clean(&status, options.allow_dirty)?;
    let revision = git(&["rev-parse", "HEAD"])?.trim().to_owned();
    let started = Instant::now();
    let mut run = record::Run {
        date: today()?,
        revision,
        dirty: !status.trim().is_empty(),
        seconds: 0.0,
        command: format!("cargo xtask verify-all {}", options.args.join(" "))
            .trim_end()
            .to_owned(),
        tools: record::tool_versions(),
        images: record::image_digests(),
        scope: options.phases.clone(),
        pending: options.phases.clone(),
        results: initial_results(&options.phases),
        perf_smoke: None,
        bench: Vec::new(),
    };
    let progress = record::write_progress(&root, &run)?;
    println!("verify-all record in progress: {}", progress.display());
    for (index, phase) in Phase::ALL.into_iter().enumerate() {
        if !run.pending.contains(&phase) {
            continue;
        }
        println!("##### verify-all {} #####", phase.name());
        run.results[index].1 = match phase {
            Phase::Bench => {
                let (records, details) = bench::run();
                run.bench = details;
                records
            }
            _ => phases::run(phase, &options),
        };
        if phase == Phase::Release {
            run.perf_smoke = crate::perf_smoke::take_report();
        }
        run.pending.retain(|pending| *pending != phase);
        run.seconds = started.elapsed().as_secs_f64();
        run.images = record::image_digests();
        record::write_progress(&root, &run)?;
    }
    let path = record::publish(&root, &run)?;
    println!("verify-all record: {}", path.display());
    outcome(&run)
}

/// 选中的阶段先记为 UNKNOWN 写进 `target/verify-all/` 的记录，中断时已完成阶段的结论保留，未结束的阶段不会被读成通过。
fn initial_results(scope: &[Phase]) -> Vec<(Phase, Vec<StepRecord>)> {
    Phase::ALL
        .into_iter()
        .map(|phase| {
            let record = match scope.contains(&phase) {
                true => unfinished(phase),
                false => skipped(phase),
            };
            (phase, vec![record])
        })
        .collect()
}

fn unfinished(phase: Phase) -> StepRecord {
    StepRecord {
        name: phase.name().to_owned(),
        verdict: Verdict::Unknown,
        seconds: 0.0,
        detail: "not finished: the phase had not completed when this record was written".to_owned(),
        command: format!("cargo xtask verify-all --only {}", phase.name()),
    }
}

fn skipped(phase: Phase) -> StepRecord {
    StepRecord {
        name: phase.name().to_owned(),
        verdict: Verdict::Skip,
        seconds: 0.0,
        detail: "excluded by --only or --skip".to_owned(),
        command: format!("cargo xtask verify-all --only {}", phase.name()),
    }
}

/// 未提交的改动不属于记录里的 revision，结论会归错对象；`--allow-dirty` 时记录注明工作区不干净。
pub(crate) fn require_clean(status: &str, allow_dirty: bool) -> Result<()> {
    if !status.trim().is_empty() && !allow_dirty {
        bail!(
            "the working tree has uncommitted changes; commit them or pass --allow-dirty:\n{status}"
        );
    }
    Ok(())
}

fn outcome(run: &record::Run) -> Result<()> {
    let (failed, unknown) = (run.count(Verdict::Fail), run.count(Verdict::Unknown));
    if failed + unknown > 0 {
        bail!("verify-all: {failed} FAIL and {unknown} UNKNOWN");
    }
    if run.partial() {
        println!(
            "verify-all: PASS for the selected phases only ({}); the excluded phases are SKIP, so this is not a full verify-all PASS",
            run.scope_names()
        );
    } else {
        println!("verify-all: PASS");
    }
    Ok(())
}

fn git(args: &[&str]) -> Result<String> {
    let output = support::output(
        Command::new("git")
            .current_dir(support::workspace_root())
            .args(args),
    )?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn today() -> Result<String> {
    let output = support::output(Command::new("date").arg("+%F"))?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}
