//! `perf-smoke --icount`：限 1 个 CPU 的 Linux 容器里用 cachegrind 数每个 HTTP 请求的指令数 Ir 与 I1 缺失，与时钟无关，可以在满载的开发机上判定，也可以对锚点检出 `--tree <dir>` 取同一口径的数字（见 `benchmark/docs/BENCH.md` 第 3.10 节）。

mod cachegrind;
mod dispatch;
mod measure;
#[cfg(test)]
mod tests;

use super::launcher::{USAGE, cargo_program, docker_args, target_volume};
use super::verdict::ICOUNT_CEILINGS;
use crate::support;
use anyhow::{Context, Result, bail};
use measure::{PROFILE_WINDOW_MS, PerRequest, job_json, median, per_request};
use std::path::PathBuf;
use std::process::Command;

/// 先出固定裸 HTTP `raw` 对照，其余探针都减去它，客户端与内核 TCP 成本随之抵消，且不经过新 HTTP 层以避免回退抵消。
const CONTROL: Probe = Probe::new("S3", "raw");
/// `#[dispatch]` 的对照是同样的 Tokio 任务调度与计数，不经 dispatch、编码与审计作用域。
const DISPATCH_CONTROL: Probe = Probe::new("dispatch", "tokio");
const PROBES: [Probe; 10] = [
    CONTROL,
    DISPATCH_CONTROL,
    Probe::new("dispatch", "kxed"),
    Probe::new("S3", "kxed"),
    Probe::new("S3", "secured"),
    Probe::new("S4", "plain"),
    Probe::new("S4", "kxed"),
    Probe::new("S4", "secured"),
    Probe::new("S9", "kxed"),
    Probe::new("S16", "kxed").at_rate(S16_RATE),
];
/// 低于 valgrind 下 16 条连接的容量（约 500 次/秒），高于它会积压而退回合批。
const S16_RATE: f64 = 250.0;
/// 与 `kxed-surfaces` 的 S3、S4 同样用 16 条连接。
const CLIENTS: usize = 16;
/// 基线与 HEAD revision 的 worker 读不同名字的环境变量，两个都设。
const JOB_VARIABLES: [&str; 2] = ["KXED_BENCH_SURFACES_JOB", "KXED_SURFACE_JOB"];
const IMAGE_VARIABLE: &str = "KXED_BENCH_DOCKER_IMAGE";
/// worker 读到它就把 Task 的空闲领取拉长到窗口之外；锚点检出的 `support.rs` 须带同一处改动，见 `benchmark/README.md`。
const QUIET_ENV: &str = "KXED_BENCH_SURFACES_QUIET_BACKGROUND";

#[derive(Clone, Copy)]
pub(super) struct Probe {
    pub surface: &'static str,
    pub mode: &'static str,
    /// 开环总速率；`None` 是闭环。
    pub rate: Option<f64>,
}

impl Probe {
    const fn new(surface: &'static str, mode: &'static str) -> Self {
        Self {
            surface,
            mode,
            rate: None,
        }
    }

    /// 闭环下 valgrind 里的完成数随 CPU 份额摆动，事件合批与定时器空转让每事件 Ir 随之漂移 3% 至 8%；固定速率让两个窗口的事件数只由窗口长度决定。
    const fn at_rate(mut self, rate: f64) -> Self {
        self.rate = Some(rate);
        self
    }

    pub(super) fn name(self) -> String {
        format!("{}/{}", self.surface, self.mode)
    }

    /// 净增相对的对照探针；S9、S16 的客户端与被测 runtime 在同一进程、没有裸实现可对照，报告全进程每操作的 Ir，含客户端收发帧。
    fn control(self) -> Option<Probe> {
        if self.is_control() {
            return None;
        }
        match self.surface {
            "S3" | "S4" => Some(CONTROL),
            "dispatch" => Some(DISPATCH_CONTROL),
            _ => None,
        }
    }

    fn is_control(self) -> bool {
        self.name() == CONTROL.name() || self.name() == DISPATCH_CONTROL.name()
    }
}

#[derive(Debug)]
struct Options {
    tree: Option<PathBuf>,
    runs: usize,
    profile: Option<String>,
    only: Vec<String>,
}

pub(super) struct Tree {
    pub root: PathBuf,
    pub volume: String,
    pub label: String,
}

fn parse(args: &[String]) -> Result<Options> {
    let mut options = Options {
        tree: None,
        runs: 1,
        profile: None,
        only: Vec::new(),
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match (arg.as_str(), args.next()) {
            ("--tree", Some(value)) => options.tree = Some(PathBuf::from(value)),
            ("--profile", Some(value)) => options.profile = Some(value.clone()),
            ("--only", Some(value)) => options.only = value.split(',').map(str::to_owned).collect(),
            ("--runs", Some(value)) => {
                options.runs = value
                    .parse()
                    .ok()
                    .filter(|n| *n >= 1)
                    .with_context(|| format!("--runs needs a positive integer, got {value}"))?;
            }
            _ => bail!("usage: cargo xtask {USAGE}"),
        }
    }
    Ok(options)
}

pub(super) fn run(args: &[String]) -> Result<()> {
    let options = parse(args)?;
    let Ok(image) = std::env::var(IMAGE_VARIABLE) else {
        bail!(
            "--icount needs {IMAGE_VARIABLE}: the image built from benchmark/perf-image/Dockerfile"
        );
    };
    support::require_images(&[(image.as_str(), "benchmark/perf-image/Dockerfile")])?;
    let tree = tree(&options)?;
    build(&image, &tree)?;
    if let Some(name) = &options.profile {
        return profile(&image, &tree, name);
    }
    let mut measured: Vec<(Probe, PerRequest)> = Vec::new();
    let selected = |probe: &Probe| options.only.is_empty() || options.only.contains(&probe.name());
    let control_needed = |control: Probe| {
        PROBES.iter().any(|probe| {
            selected(probe) && probe.control().is_some_and(|c| c.name() == control.name())
        })
    };
    for probe in PROBES {
        let wanted = selected(&probe) || (probe.is_control() && control_needed(probe));
        if !wanted {
            continue;
        }
        let mut runs = Vec::new();
        for _ in 0..options.runs {
            let measured = if probe.surface == "dispatch" {
                dispatch::per_call(&image, &tree, probe)?
            } else {
                per_request(&image, &tree, probe)?
            };
            match measured {
                Some(per) => runs.push(per),
                None => break,
            }
        }
        if runs.is_empty() {
            println!(
                "ICOUNT {} {} SKIP the revision has no such mode",
                tree.label,
                probe.name()
            );
        } else {
            measured.push((probe, median(&runs)));
        }
    }
    report(
        &tree,
        &measured,
        options.tree.is_none() && options.only.is_empty(),
    )
}

fn tree(options: &Options) -> Result<Tree> {
    let Some(root) = &options.tree else {
        let root = support::workspace_root();
        return Ok(Tree {
            volume: target_volume(&root),
            root,
            label: "HEAD".to_owned(),
        });
    };
    let root = root
        .canonicalize()
        .with_context(|| format!("--tree {} does not exist", root.display()))?;
    let label = root.file_name().map_or_else(
        || "tree".to_owned(),
        |name| name.to_string_lossy().into_owned(),
    );
    let slug: String = label
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    Ok(Tree {
        volume: format!("kxed-perf-icount-{slug}:/target"),
        root,
        label,
    })
}

fn build(image: &str, tree: &Tree) -> Result<()> {
    let cargo: Vec<String> = [
        "build",
        "--locked",
        "--release",
        "-p",
        "kxed-bench",
        "--bin",
        "kxed-surfaces",
        "--bin",
        "kxed-dispatch-orchestrator",
    ]
    .map(str::to_owned)
    .into();
    let program = cargo_program(&cargo);
    let args = docker_args(image, &tree.root, &tree.volume, false, &[], &program);
    support::run(Command::new("docker").args(args))
}

/// 探针相对 `S3/raw` 固定裸对照的净增：客户端与内核收发两边相同，差值反映框架与自有 HTTP 层的每请求成本。
fn net(measured: &[(Probe, PerRequest)], probe: Probe) -> Option<PerRequest> {
    let own = measured.iter().find(|(p, _)| p.name() == probe.name())?.1;
    let Some(control) = probe.control() else {
        return Some(own);
    };
    let control = measured.iter().find(|(p, _)| p.name() == control.name())?.1;
    Some(PerRequest {
        ir: own.ir - control.ir,
        i1_misses: own.i1_misses - control.i1_misses,
        requests: own.requests,
    })
}

fn report(tree: &Tree, measured: &[(Probe, PerRequest)], judged: bool) -> Result<()> {
    let mut failures = Vec::new();
    let mut unjudged = Vec::new();
    for (probe, per) in measured {
        let net = net(measured, *probe);
        println!(
            "ICOUNT {} {} ir={:.0} i1_miss={:.2} requests={} net_ir={} net_i1_miss={}",
            tree.label,
            probe.name(),
            per.ir,
            per.i1_misses,
            per.requests,
            net.map_or("n/a".to_owned(), |n| format!("{:.0}", n.ir)),
            net.map_or("n/a".to_owned(), |n| format!("{:.2}", n.i1_misses)),
        );
        let Some(net) = net.filter(|_| !probe.is_control()) else {
            continue;
        };
        match ICOUNT_CEILINGS.iter().find(|c| c.0 == probe.name()) {
            None => unjudged.push(probe.name()),
            Some((name, ir, i1)) if net.ir > *ir || net.i1_misses > *i1 => failures.push(format!(
                "{name} net ir {:.0} (ceiling {ir}) or net i1 miss {:.2} (ceiling {i1})",
                net.ir, net.i1_misses
            )),
            Some(_) => {}
        }
    }
    if !judged {
        return Ok(());
    }
    if !failures.is_empty() {
        println!("PERF_SMOKE_ICOUNT FAIL");
        bail!("perf-smoke --icount FAIL: {}", failures.join("; "));
    }
    if !unjudged.is_empty() {
        println!("PERF_SMOKE_ICOUNT UNKNOWN");
        bail!(
            "perf-smoke --icount UNKNOWN: no ceiling for {}",
            unjudged.join(", ")
        );
    }
    println!("PERF_SMOKE_ICOUNT PASS");
    Ok(())
}

/// callgrind 对单个探针的一次长窗口做函数级归因：先按独占、再按含被调用者各列全部函数（输出很长，重定向到文件再用 rg 筛）。
fn profile(image: &str, tree: &Tree, name: &str) -> Result<()> {
    let probe = PROBES
        .iter()
        .find(|probe| probe.name() == name)
        .with_context(|| format!("--profile needs one of the probes, got {name}"))?;
    let job = job_json(*probe, PROFILE_WINDOW_MS);
    let mut envs: Vec<(&str, &str)> = JOB_VARIABLES
        .iter()
        .map(|name| (*name, job.as_str()))
        .collect();
    envs.push((QUIET_ENV, "1"));
    let script = "valgrind --tool=callgrind --callgrind-out-file=/tmp/callgrind.out /target/release/kxed-surfaces 2>/dev/null | tail -n 1 | sed 's/^/SAMPLE /'; for mode in no yes; do echo \"== inclusive=$mode\"; callgrind_annotate --inclusive=$mode /tmp/callgrind.out --threshold=100; done";
    let program: Vec<String> = ["sh", "-c", script].map(str::to_owned).into();
    let args = docker_args(image, &tree.root, &tree.volume, true, &envs, &program);
    support::run(Command::new("docker").args(args))
}
