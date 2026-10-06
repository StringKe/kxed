use super::{lock, targets, Target};
use crate::support::{self, toolchain::parse_channel};
use anyhow::{bail, Context, Result};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const DEFAULT_SECONDS: u64 = 60;
/// ASan 加 debug assertions 下本机 M 系列每秒数千次；低于此值说明 target 卡在慢路径，结果不能算覆盖。
pub(super) const MIN_EXECS_PER_SECOND: u64 = 200;
const ARTIFACT_PREFIXES: [&str; 4] = ["crash-", "timeout-", "oom-", "leak-"];
/// macOS 的 ld 拒绝链接被 ASan 插桩的 inventory 构造器（dtolnay/inventory#90），macOS 只能不带 sanitizer；
/// Linux 上跑 ASan。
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
    pub(super) fn parse(args: &[String]) -> Result<Self> {
        let parallelism = std::thread::available_parallelism().map_or(1, |count| count.get());
        let mut options = Self {
            seconds: DEFAULT_SECONDS,
            targets: Vec::new(),
            jobs: (parallelism / 2).max(1),
        };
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
                    let report = run_target(&root, &channel, target, options.seconds)
                        .unwrap_or_else(|error| format!("FAIL {} {error:#}", target.name));
                    println!("{report}");
                    reports
                        .lock()
                        .expect("report lock")
                        .push((target.name.clone(), report));
                }
            });
        }
    });
    let mut reports = reports.into_inner().expect("report lock");
    reports.sort();
    println!("fuzz summary ({}s per target):", options.seconds);
    reports
        .iter()
        .for_each(|(_, report)| println!("  {report}"));
    let failed = reports
        .iter()
        .filter(|(_, report)| report.starts_with("FAIL"))
        .count();
    if failed > 0 {
        bail!(
            "{failed} of {} fuzz targets failed; inputs are under fuzz/artifacts/<target>/",
            reports.len()
        );
    }
    Ok(())
}

fn run_target(root: &Path, channel: &str, target: &Target, seconds: u64) -> Result<String> {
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
    Ok(match verdict(status.success(), &found, &stats, seconds) {
        Ok(()) => format!("PASS {detail}"),
        Err(reason) => format!("FAIL {detail}: {reason}"),
    })
}

fn show(value: Option<u64>) -> String {
    value.map_or_else(|| "?".to_string(), |value| value.to_string())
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

#[derive(Debug, Default, PartialEq)]
pub(super) struct Stats {
    pub executed: Option<u64>,
    pub cov: Option<u64>,
    pub corpus: Option<u64>,
}

impl Stats {
    /// `stat::` 行来自 `-print_final_stats=1`；cov 与 corp 取最后一条状态行，只用于汇报。
    pub(super) fn parse(log: &str) -> Self {
        let mut stats = Self::default();
        for line in log.lines() {
            if let Some(value) = line.strip_prefix("stat::number_of_executed_units:") {
                stats.executed = value.trim().parse().ok();
            }
            if line.starts_with('#') && line.contains(" cov: ") {
                stats.cov = field(line, "cov:");
                stats.corpus = field(line, "corp:");
            }
        }
        stats
    }
}

fn field(line: &str, key: &str) -> Option<u64> {
    let mut words = line.split_whitespace();
    words.find(|word| *word == key)?;
    words.next()?.split('/').next()?.parse().ok()
}

pub(super) fn verdict(
    success: bool,
    found: &[String],
    stats: &Stats,
    seconds: u64,
) -> Result<(), String> {
    if !found.is_empty() {
        return Err(format!("libFuzzer saved {}", found.join(", ")));
    }
    if !success {
        return Err("libFuzzer exited with failure".to_string());
    }
    let executed = stats.executed.ok_or("libFuzzer printed no final stats")?;
    let floor = MIN_EXECS_PER_SECOND * seconds;
    if executed < floor {
        return Err(format!(
            "executed {executed} inputs, below the floor of {floor} ({MIN_EXECS_PER_SECOND}/s)"
        ));
    }
    Ok(())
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

/// 显式设置 `RUSTUP_TOOLCHAIN`，覆盖启动时固定的稳定版 channel；`rustup toolchain install` 对已装的日期是 no-op。
fn prepare(root: &Path) -> Result<String> {
    let channel = parse_channel(
        &fs::read_to_string(root.join("fuzz/rust-toolchain.toml"))?,
        "fuzz/rust-toolchain.toml",
    )?;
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

/// fuzz 产物固定在 `fuzz/target`，外部 `CARGO_TARGET_DIR` 会让 nightly 与 ASan 产物混进稳定版目录。
fn nightly(root: &Path, channel: &str) -> Command {
    let mut command = Command::new("cargo");
    command
        .current_dir(root)
        .env("RUSTUP_TOOLCHAIN", channel)
        .env_remove("CARGO_TARGET_DIR");
    command
}

fn cargo_fuzz(root: &Path, channel: &str) -> Command {
    let mut command = nightly(root, channel);
    command.arg("fuzz");
    command
}
