//! verify-all 的 bench 阶段：约 20 分钟内跑 `docs/BENCH.md` 第 5 节完整门禁中最有代表性的一组，
//! 刷新 perf-smoke 的同轮比值看不到的绝对门槛；全量 `kxed-saturate all` 与 `kxed-surfaces all` 仍按 bench-gate skill 运行。

use crate::perf_smoke::BASELINE_VARIABLES;
use crate::support::{self, evidence::StepRecord, evidence::Verdict};
use anyhow::{Context, Result};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

/// perf-smoke 已跑的面不重复；S12、S12b、S18、S23 需要外部服务，不在这里。
pub(super) const SURFACES: [&str; 10] = [
    "S4", "S6", "S8", "S9", "S11", "S13", "S17", "S19", "S20", "S24",
];
/// `saturate-l17-l49-memory` 的解除条件是当前 revision 上各跑 3 次。
pub(super) const SATURATE: [&str; 2] = ["L17", "L49-search"];
const SATURATE_RUNS: usize = 3;

pub(super) struct Bench {
    pub name: String,
    pub binary: &'static str,
    pub args: Vec<&'static str>,
    pub env: Vec<(&'static str, &'static str)>,
    pub marker: &'static str,
    /// 写进记录的输出行前缀；其余逐轮样本只留在终端输出里。
    pub keep: &'static [&'static str],
}

impl Bench {
    pub(super) fn replay(&self) -> String {
        let env: Vec<String> = self
            .env
            .iter()
            .map(|(key, value)| format!("{key}={value} "))
            .collect();
        format!(
            "{}./target/release/{} {}",
            env.concat(),
            self.binary,
            self.args.join(" ")
        )
        .trim_end()
        .to_owned()
    }
}

pub(super) fn plan() -> Vec<Bench> {
    let mut plan = vec![
        Bench {
            name: "kxed-gates".into(),
            binary: "kxed-gates",
            args: Vec::new(),
            env: Vec::new(),
            marker: "GATES PASS",
            keep: &["B", "F", "CAP", "GATES"],
        },
        Bench {
            name: "kxed-orchestrator N=10".into(),
            binary: "kxed-orchestrator",
            args: Vec::new(),
            env: vec![("KXED_N", "10")],
            marker: "ORCH PASS",
            keep: &["O", "FAIL"],
        },
        Bench {
            name: "kxed-surfaces N=1".into(),
            binary: "kxed-surfaces",
            args: SURFACES.to_vec(),
            env: vec![
                ("KXED_SURFACES_N", "1"),
                ("KXED_SURFACES_SECS", "2"),
                ("KXED_BENCH_LAUNCHER", "local"),
            ],
            marker: "SURFACES PASS",
            keep: &[
                "SURFACE_SUMMARY",
                "SURFACE_BUDGET",
                "SURFACE_FAIL",
                "SURFACES",
            ],
        },
    ];
    plan.extend((1..=SATURATE_RUNS).map(|run| Bench {
        name: format!("kxed-saturate run {run}"),
        binary: "kxed-saturate",
        args: SATURATE.to_vec(),
        env: Vec::new(),
        marker: "SATURATE PASS",
        keep: &["SAT"],
    }));
    plan
}

/// 每个 binary 记一步；输出里的判定行另行返回，由记录写成「bench 明细」。
pub(super) fn run() -> (Vec<StepRecord>, Vec<(String, Vec<String>)>) {
    let root = support::workspace_root();
    let plan = plan();
    let started = Instant::now();
    let mut build = Command::new("cargo");
    build.current_dir(&root).args([
        "build",
        "--locked",
        "--release",
        "-p",
        "kxed-bench",
        "--bins",
    ]);
    let replay = support::command_display(&build);
    let built = support::run(&mut build).and_then(|()| support::target_directory(&root));
    let seconds = started.elapsed().as_secs_f64();
    let release = match built {
        Ok(directory) => directory.join("release"),
        Err(error) => {
            let mut records = vec![StepRecord::from_outcome(
                "build",
                replay,
                seconds,
                &Err(error),
            )];
            records.extend(plan.iter().map(|bench| {
                step(
                    bench,
                    Verdict::Unknown,
                    0.0,
                    "not run after build failed".into(),
                )
            }));
            return (records, Vec::new());
        }
    };
    let mut records = vec![step_named(
        "build",
        replay,
        Verdict::Pass,
        seconds,
        String::new(),
    )];
    let mut details = Vec::new();
    for bench in &plan {
        let started = Instant::now();
        let outcome = capture(&mut command(&release, bench));
        let seconds = started.elapsed().as_secs_f64();
        let (verdict, detail, kept) = judge(bench, outcome);
        records.push(step(bench, verdict, seconds, detail));
        details.push((bench.name.clone(), kept));
    }
    (records, details)
}

fn command(release: &Path, bench: &Bench) -> Command {
    let mut command = Command::new(release.join(bench.binary));
    command
        .current_dir(support::workspace_root())
        .args(&bench.args)
        .env("MALLOC_ARENA_MAX", "2");
    for (key, value) in &bench.env {
        command.env(key, value);
    }
    for variable in BASELINE_VARIABLES {
        command.env_remove(variable);
    }
    command
}

/// 成功标记与零退出码同时成立才 PASS；失败时说明栏写 FAIL 诊断行，没有诊断行时写退出状态。
pub(super) fn judge(
    bench: &Bench,
    outcome: Result<(bool, Vec<String>)>,
) -> (Verdict, String, Vec<String>) {
    let (exited_ok, lines) = match outcome {
        Ok(captured) => captured,
        Err(error) => return (Verdict::Fail, format!("{error:#}"), Vec::new()),
    };
    let kept: Vec<String> = lines
        .iter()
        .filter(|line| bench.keep.iter().any(|prefix| line.starts_with(prefix)))
        .cloned()
        .collect();
    if exited_ok && lines.iter().any(|line| line == bench.marker) {
        return (Verdict::Pass, bench.marker.to_owned(), kept);
    }
    let failures: Vec<&str> = lines
        .iter()
        .filter(|line| line.contains("FAIL") || line.contains("UNKNOWN setup"))
        .map(String::as_str)
        .collect();
    let detail = match failures.is_empty() {
        true => format!(
            "exited {} without {}",
            if exited_ok { "0" } else { "non-zero" },
            bench.marker
        ),
        false => failures.join("; "),
    };
    (Verdict::Fail, detail, kept)
}

fn step(bench: &Bench, verdict: Verdict, seconds: f64, detail: String) -> StepRecord {
    step_named(&bench.name, bench.replay(), verdict, seconds, detail)
}

fn step_named(
    name: &str,
    command: String,
    verdict: Verdict,
    seconds: f64,
    detail: String,
) -> StepRecord {
    StepRecord {
        name: name.to_owned(),
        verdict,
        seconds,
        detail,
        command,
    }
}

/// stdout 与 stderr 都边打印边收集：FAIL 诊断有的 binary 写在 stderr，长时间运行时也要看得到进度。
fn capture(command: &mut Command) -> Result<(bool, Vec<String>)> {
    println!("+ {}", support::command_display(command));
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("could not run {}", support::command_display(command)))?;
    let stderr = child
        .stderr
        .take()
        .context("benchmark stderr is not piped")?;
    let errors = std::thread::spawn(move || {
        BufReader::new(stderr)
            .lines()
            .map_while(|line| line.ok())
            .inspect(|line| eprintln!("{line}"))
            .collect::<Vec<_>>()
    });
    let stdout = child
        .stdout
        .take()
        .context("benchmark stdout is not piped")?;
    let mut lines = Vec::new();
    for line in BufReader::new(stdout).lines() {
        let line = line?;
        println!("{line}");
        lines.push(line);
    }
    let status = child.wait()?;
    lines.extend(errors.join().unwrap_or_default());
    Ok((status.success(), lines))
}

#[cfg(test)]
mod tests {
    use super::{judge, plan};
    use crate::support::evidence::Verdict;

    #[test]
    fn the_bench_phase_runs_the_absolute_gates_and_three_saturate_rounds() {
        let plan = plan();
        let names: Vec<&str> = plan.iter().map(|bench| bench.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "kxed-gates",
                "kxed-orchestrator N=10",
                "kxed-surfaces N=1",
                "kxed-saturate run 1",
                "kxed-saturate run 2",
                "kxed-saturate run 3"
            ]
        );
        assert_eq!(
            plan[1].replay(),
            "KXED_N=10 ./target/release/kxed-orchestrator"
        );
        assert_eq!(
            plan[3].replay(),
            "./target/release/kxed-saturate L17 L49-search"
        );
        assert!(
            plan[2].replay().contains("KXED_SURFACES_N=1 "),
            "{}",
            plan[2].replay()
        );
    }

    #[test]
    fn a_bench_passes_only_with_its_marker_and_a_zero_exit() {
        let orchestrator = &plan()[1];
        let lines = |text: &str| text.lines().map(str::to_owned).collect::<Vec<_>>();
        let passed = lines("noise\nO6 22ms\nORCH PASS\n");
        let (verdict, detail, kept) = judge(orchestrator, Ok((true, passed.clone())));
        assert_eq!((verdict, detail.as_str()), (Verdict::Pass, "ORCH PASS"));
        assert_eq!(kept, ["O6 22ms", "ORCH PASS"]);
        let (verdict, detail, _) = judge(orchestrator, Ok((false, passed)));
        assert_eq!(verdict, Verdict::Fail);
        assert_eq!(detail, "exited non-zero without ORCH PASS");
        let failed = lines("O1 2500ms\nFAIL O1 2500ms > 2000ms\n");
        let (verdict, detail, kept) = judge(orchestrator, Ok((false, failed)));
        assert_eq!(
            (verdict, detail.as_str()),
            (Verdict::Fail, "FAIL O1 2500ms > 2000ms")
        );
        assert_eq!(kept.len(), 2);
        let saturate = &plan()[3];
        let unknown = lines("SAT L17 UNKNOWN setup: no fd count\n");
        let (verdict, detail, _) = judge(saturate, Ok((false, unknown)));
        assert_eq!(
            (verdict, detail.as_str()),
            (Verdict::Fail, "SAT L17 UNKNOWN setup: no fd count")
        );
        let (verdict, _, _) = judge(saturate, Err(anyhow::anyhow!("could not run")));
        assert_eq!(verdict, Verdict::Fail);
    }
}
