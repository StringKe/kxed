use super::stats::{show, verdict, Stats};
use super::{lock, targets, Target};
use crate::support::evidence::{StepRecord, Verdict};
use crate::support::{self, toolchain::parse_channel};
use anyhow::{bail, Context, Result};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

pub(super) const DEFAULT_SECONDS: u64 = 60;
const ARTIFACT_PREFIXES: [&str; 4] = ["crash-", "timeout-", "oom-", "leak-"];
/// macOS 的 ld 拒绝链接被 ASan 插桩的 inventory 构造器（dtolnay/inventory#90），macOS 只能不带 sanitizer，Linux 上跑 ASan。
const SANITIZER: &str = if cfg!(target_os = "macos") {
    "none"
} else {
    "address"
};
const BUILD_FLAGS: [&str; 6] = ["-O", "-a", "-s", SANITIZER, "--fuzz-dir", "fuzz"];

#[derive(Debug, PartialEq)]
pub(super) struct Options {
    pub seconds: u64,
    pub targets: Vec<String>,
    pub jobs: usize,
}

impl Options {
    /// 全部 target、每个 `seconds` 秒，并行度取 CPU 的一半。
    pub(super) fn every_target(seconds: u64) -> Self {
        let parallelism = std::thread::available_parallelism().map_or(1, |count| count.get());
        Self {
            seconds,
            targets: Vec::new(),
            jobs: (parallelism / 2).max(1),
        }
    }

    pub(super) fn parse(args: &[String]) -> Result<Self> {
        let mut options = Self::every_target(DEFAULT_SECONDS);
        let mut args = args.iter();
        while let Some(flag) = args.next() {
            let value = args
                .next()
                .with_context(|| format!("{flag} requires a value"))?;
            match flag.as_str() {
                "--seconds" => {
                    options.seconds = value
                        .parse()
                        .ok()
                        .filter(|seconds| *seconds > 0)
                        .with_context(|| {
                            format!("--seconds must be a positive integer, got {value}")
                        })?
                }
                "--jobs" => {
                    options.jobs =
                        value
                            .parse()
                            .ok()
                            .filter(|jobs| *jobs > 0)
                            .with_context(|| {
                                format!("--jobs must be a positive integer, got {value}")
                            })?
                }
                "--target" => options.targets.push(value.clone()),
                _ => bail!("unknown fuzz run option {flag}"),
            }
        }
        Ok(options)
    }
}

pub(super) fn select(all: Vec<Target>, wanted: &[String]) -> Result<Vec<Target>> {
    if let Some(unknown) = wanted
        .iter()
        .find(|name| !all.iter().any(|target| &target.name == *name))
    {
        bail!("unknown fuzz target {unknown}; see `cargo xtask fuzz list`");
    }
    Ok(all
        .into_iter()
        .filter(|target| wanted.is_empty() || wanted.contains(&target.name))
        .collect())
}

pub(super) fn fuzz(options: &Options) -> Result<()> {
    let records = records(options)?;
    let failed = records
        .iter()
        .filter(|record| record.verdict != Verdict::Pass)
        .count();
    if failed > 0 {
        bail!(
            "{failed} of {} fuzz targets failed; inputs are under fuzz/artifacts/<target>/",
            records.len()
        );
    }
    Ok(())
}

/// 每个 target 一条记录；构建或种子测试失败时返回错误，由调用方整体记为 FAIL。
pub(super) fn records(options: &Options) -> Result<Vec<StepRecord>> {
    lock::check()?;
    let root = support::workspace_root();
    let targets = select(targets()?, &options.targets)?;
    let channel = prepare(&root)?;
    let corpus = root.join("fuzz/corpus");
    support::run(
        nightly(&root, &channel)
            .args(["test", "--locked", "--manifest-path", "fuzz/Cargo.toml"])
            .env("KXED_FUZZ_SEED_DIR", &corpus),
    )?;
    let mut build = cargo_fuzz(&root, &channel);
    build.arg("build").args(BUILD_FLAGS);
    if let [only] = targets.as_slice() {
        build.arg(&only.name);
    }
    support::run(&mut build)?;
    fs::create_dir_all(root.join("fuzz/logs"))?;
    let next = AtomicUsize::new(0);
    let reports = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..options.jobs.min(targets.len()) {
            scope.spawn(|| {
                while let Some(target) = targets.get(next.fetch_add(1, Ordering::SeqCst)) {
                    let started = Instant::now();
                    let outcome = run_target(&root, &channel, target, options.seconds);
                    let (verdict, detail) = match outcome {
                        Ok(Ok(detail)) => (Verdict::Pass, detail),
                        Ok(Err(detail)) => (Verdict::Fail, detail),
                        Err(error) => (Verdict::Fail, format!("{} {error:#}", target.name)),
                    };
                    reports.lock().expect("report lock").push(StepRecord {
                        name: format!("fuzz {}", target.name),
                        verdict,
                        seconds: started.elapsed().as_secs_f64(),
                        detail,
                        command: format!(
                            "cargo xtask fuzz run --seconds {} --target {}",
                            options.seconds, target.name
                        ),
                    });
                }
            });
        }
    });
    let mut reports = reports.into_inner().expect("report lock");
    reports.sort_by(|left, right| left.name.cmp(&right.name));
    let stdout = io::stdout();
    let mut output = stdout.lock();
    if !write_line(
        &mut output,
        &format!("fuzz summary ({}s per target):", options.seconds),
    )? {
        return Ok(reports);
    }
    for record in &reports {
        if !write_line(
            &mut output,
            &format!("  {} {}", record.verdict.label(), record.detail),
        )? {
            break;
        }
    }
    Ok(reports)
}

pub(super) fn write_line<W: Write>(output: &mut W, line: &str) -> Result<bool> {
    match writeln!(output, "{line}") {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// 内层 `Err` 是 libFuzzer 判定的失败，外层 `Err` 是没能运行起来。
fn run_target(
    root: &Path,
    channel: &str,
    target: &Target,
    seconds: u64,
) -> Result<Result<String, String>> {
    let name = &target.name;
    let artifacts = root.join("fuzz/artifacts").join(name);
    fs::create_dir_all(root.join("fuzz/corpus").join(name))?;
    fs::create_dir_all(&artifacts)?;
    let before = findings(&artifacts)?;
    let log_path = root.join("fuzz/logs").join(format!("{name}.log"));
    let log = File::create(&log_path)?;
    let mut command = cargo_fuzz(root, channel);
    command.arg("run").args(BUILD_FLAGS).args([
        name.as_str(),
        &format!("fuzz/corpus/{name}"),
        "--",
    ]);
    command.args([
        format!("-max_total_time={seconds}"),
        "-timeout=10".into(),
        "-rss_limit_mb=2048".into(),
        format!("-max_len={}", target.max_len),
        "-print_final_stats=1".into(),
    ]);
    let dict = root.join("fuzz/dict").join(format!("{name}.dict"));
    if dict.is_file() {
        command.arg(format!("-dict={}", dict.display()));
    }
    let status = command
        .stdout(log.try_clone()?)
        .stderr(log)
        .status()
        .with_context(|| format!("could not run {}", support::command_display(&command)))?;
    let found: Vec<String> = findings(&artifacts)?.difference(&before).cloned().collect();
    let stats = Stats::parse(&fs::read_to_string(&log_path)?);
    let detail = format!(
        "{name} execs={} cov={} corp={} log={}",
        show(stats.executed),
        show(stats.cov),
        show(stats.corpus),
        log_path.display()
    );
    Ok(verdict(status.success(), &found, &stats, seconds)
        .map(|()| detail.clone())
        .map_err(|reason| format!("{detail}: {reason}")))
}

fn findings(dir: &Path) -> Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if ARTIFACT_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
        {
            names.insert(name);
        }
    }
    Ok(names)
}

/// `fuzz/regressions/<target>/` 里是修复过的崩溃输入，逐个文件执行一次，不做变异。
pub(super) fn replay() -> Result<()> {
    let root = support::workspace_root();
    lock::check()?;
    let mut cases = Vec::new();
    for target in targets()? {
        let dir = root.join("fuzz/regressions").join(&target.name);
        if dir.is_dir() {
            let mut files: Vec<PathBuf> = fs::read_dir(&dir)?
                .map(|entry| entry.map(|entry| entry.path()))
                .collect::<Result<_, _>>()?;
            files.sort();
            if !files.is_empty() {
                cases.push((target.name, files));
            }
        }
    }
    if cases.is_empty() {
        println!("fuzz/regressions holds no inputs");
        return Ok(());
    }
    let channel = prepare(&root)?;
    for (name, files) in cases {
        support::run(
            cargo_fuzz(&root, &channel)
                .arg("run")
                .args(BUILD_FLAGS)
                .arg(&name)
                .args(&files)
                .args(["--", "-runs=1"]),
        )?;
    }
    Ok(())
}

pub(super) fn cmin(name: &str) -> Result<()> {
    let root = support::workspace_root();
    lock::check()?;
    select(targets()?, &[name.to_string()])?;
    let channel = prepare(&root)?;
    support::run(
        cargo_fuzz(&root, &channel)
            .arg("cmin")
            .args(BUILD_FLAGS)
            .args([name, &format!("fuzz/corpus/{name}")]),
    )
}

/// `rustup toolchain install` 对已装的日期是 no-op。
fn prepare(root: &Path) -> Result<String> {
    let channel = channel(root)?;
    support::run(Command::new("rustup").args([
        "toolchain",
        "install",
        &channel,
        "--profile",
        "minimal",
    ]))?;
    if support::output(cargo_fuzz(root, &channel).arg("--version")).is_err() {
        bail!(
            "cargo-fuzz is not installed; run `cargo install cargo-fuzz --version 0.13.2 --locked`"
        );
    }
    Ok(channel)
}

pub(super) fn channel(root: &Path) -> Result<String> {
    parse_channel(
        &fs::read_to_string(root.join("fuzz/rust-toolchain.toml"))?,
        "fuzz/rust-toolchain.toml",
    )
}

/// mise shim 会按目录重新注入 `RUSTUP_TOOLCHAIN`，只设环境变量选不中 nightly；`rustup run` 把 rustup proxy 放到 PATH 最前使 cargo-fuzz 调起的 cargo 与 rustc 也落在同一 nightly，同时移除外部 `CARGO_TARGET_DIR` 避免 nightly 与 ASan 产物混进稳定版目录。
pub(super) fn nightly(root: &Path, channel: &str) -> Command {
    let mut command = Command::new("rustup");
    command
        .current_dir(root)
        .args(["run", channel, "cargo"])
        .env_remove("CARGO_TARGET_DIR");
    command
}

fn cargo_fuzz(root: &Path, channel: &str) -> Command {
    let mut command = nightly(root, channel);
    command.arg("fuzz");
    command
}
