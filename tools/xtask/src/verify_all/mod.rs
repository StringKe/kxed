//! 发布前与定时运行的收尾入口：gate、release、测试服务、真实库轮次、fuzz 与可靠性场景依次各跑一遍，
//! 不在首个失败处停止，结果按 revision 写进 `docs/verification/` 并登记到索引；有 FAIL 或 UNKNOWN 时以非零退出。

mod phases;
mod record;
#[cfg(test)]
mod tests;

use crate::services::{Kv, Sql};
use crate::support::{self, evidence::StepRecord, evidence::Verdict};
use anyhow::{bail, Context, Result};
use std::fs::File;
use std::process::Command;
use std::time::Instant;

pub const USAGE: &str = "verify-all [--only <phase>] [--skip <phase>]... [--sql pg,mysql,tidb] [--kv redis,valkey] [--fuzz-seconds <n>] [--allow-dirty]";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Gate,
    Release,
    ServicesUp,
    Rounds,
    Fuzz,
    Reliability,
}

impl Phase {
    pub const ALL: [Self; 6] = [
        Self::Gate,
        Self::Release,
        Self::ServicesUp,
        Self::Rounds,
        Self::Fuzz,
        Self::Reliability,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Gate => "gate",
            Self::Release => "release",
            Self::ServicesUp => "services-up",
            Self::Rounds => "rounds",
            Self::Fuzz => "fuzz",
            Self::Reliability => "reliability",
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
    let mut results: Vec<(Phase, Vec<StepRecord>)> = Vec::new();
    for phase in Phase::ALL {
        let records = if options.phases.contains(&phase) {
            println!("##### verify-all {} #####", phase.name());
            phases::run(phase, &options)
        } else {
            vec![skipped(phase)]
        };
        results.push((phase, records));
    }
    let run = record::Run {
        date: today()?,
        revision,
        dirty: !status.trim().is_empty(),
        seconds: started.elapsed().as_secs_f64(),
        command: format!("cargo xtask verify-all {}", options.args.join(" "))
            .trim_end()
            .to_owned(),
        tools: record::tool_versions(),
        images: record::image_digests(),
        results,
    };
    let path = record::write(&root, &run)?;
    println!("verify-all record: {}", path.display());
    outcome(&run.results)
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
        bail!("the working tree has uncommitted changes; commit them or pass --allow-dirty:\n{status}");
    }
    Ok(())
}

pub(crate) fn outcome(results: &[(Phase, Vec<StepRecord>)]) -> Result<()> {
    let count = |verdict| {
        results
            .iter()
            .flat_map(|(_, records)| records)
            .filter(|record| record.verdict == verdict)
            .count()
    };
    let (failed, unknown) = (count(Verdict::Fail), count(Verdict::Unknown));
    if failed + unknown > 0 {
        bail!("verify-all: {failed} FAIL and {unknown} UNKNOWN");
    }
    println!("verify-all: PASS");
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
