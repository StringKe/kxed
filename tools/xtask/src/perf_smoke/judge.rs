//! 冒烟的判定只读测量输出、不启动进程：`mod.rs` 跑完测量后交给 `judge`，注入回退的样本输出走同一条判定，复跑、多数表决与预算的拦截能力因此能用样本证明（`judge_tests.rs` 注入三种稳定回退）。

use super::launcher::Mode;
use super::report::{self, Check, GateRun, Report};
use super::{passed, profile, unknown_items, verdict, BUDGETED};

/// 一个 bench 进程的结局：是否以零退出，以及收集到的 stdout。
pub(super) type Run = (bool, String);

pub(super) struct Measured {
    pub gates: Vec<Run>,
    pub channel: Run,
    pub surfaces: Run,
    /// 首轮失败全来自预算超限或过载恢复时，`verdict::retriable_surfaces` 选出的面复跑一次的输出。
    pub rerun: Option<Run>,
}

#[derive(Debug, PartialEq)]
pub(super) enum Conclusion {
    Pass,
    Fail(String),
    /// 不在校准画像上而未判定的项。
    Unknown(Vec<String>),
}

pub(super) struct Judged {
    /// 判定明细之前打印的说明。
    pub notes: Vec<String>,
    /// `--- perf-smoke ---` 之后打印的明细。
    pub summary: Vec<String>,
    pub report: Report,
    pub conclusion: Conclusion,
}

pub(super) fn judge(measured: &Measured, mode: &Mode) -> Judged {
    let ceilings = match mode {
        Mode::Host => verdict::CEILINGS,
        Mode::OneVcpu => verdict::ONE_VCPU_CEILINGS,
    };
    let rate_judged = *mode == Mode::Host;
    let mut notes = Vec::new();
    let mut failures = Vec::new();
    let mut gate_ratios = Vec::new();
    let mut gate_checks = Vec::new();
    let mut hosts = Vec::new();
    let mut rate_failed_runs = 0;
    for (index, (gates_ok, gates_out)) in measured.gates.iter().enumerate() {
        let ordinal = index + 1;
        let outcome = report::gate_run(*gates_ok, gates_out);
        match &outcome {
            GateRun::Passed => {}
            GateRun::RateOnly(_) => rate_failed_runs += 1,
            GateRun::Contract(found) => failures.extend(
                found
                    .iter()
                    .map(|failure| format!("kxed-gates run {ordinal} contract: {failure}")),
            ),
        }
        gate_checks.push(report::gate_check(ordinal, &outcome, rate_judged));
        gate_ratios.extend(verdict::gates(gates_out));
        hosts.extend(verdict::host_rate(gates_out));
    }
    let runs = measured.gates.len();
    if let Some(failure) = report::rate_failure(rate_failed_runs, runs, rate_judged) {
        failures.push(failure);
    } else if rate_failed_runs > 0 {
        let note = if rate_judged {
            "the majority passed, judged like the median ratios"
        } else {
            "the one-vCPU container records rate floors as INFO and judges only FAIL_CONTRACT"
        };
        notes.push(format!(
            "kxed-gates --single-process missed a rate floor in {rate_failed_runs} of {runs} runs; {note}"
        ));
    }
    let (channel_ok, channel_out) = &measured.channel;
    if !channel_ok {
        failures.push("kxed-gates --channel-control did not finish".to_owned());
    }
    let (first_ok, surfaces_out) = &measured.surfaces;
    let mut budget_out = surfaces_out.as_str();
    let mut rerun_checks = Vec::new();
    let retriable = verdict::retriable_surfaces(surfaces_out, &BUDGETED);
    let surfaces_ok = match (retriable, &measured.rerun) {
        (Some(rerun), Some((retry_ok, retry_out))) => {
            rerun_checks = report::rerun_checks(surfaces_out, &rerun);
            if rerun
                .iter()
                .any(|surface| BUDGETED.contains(&surface.as_str()))
            {
                budget_out = retry_out.as_str();
            }
            *retry_ok && passed(retry_out)
        }
        _ => *first_ok && passed(surfaces_out),
    };
    if !surfaces_ok {
        failures.push("kxed-surfaces did not print SURFACES PASS".to_owned());
    }
    failures.extend(verdict::budgets(budget_out, &BUDGETED));
    let mut ratios = verdict::medians(gate_ratios);
    ratios.extend(verdict::channel(channel_out));
    ratios.extend(verdict::surfaces(surfaces_out));
    ratios.extend(verdict::host_normalised(hosts, surfaces_out));
    let mut checks = verdict::judge(&ratios, ceilings);
    let host = profile::measured(surfaces_out);
    let reference = match mode {
        Mode::Host => profile::CALIBRATED,
        Mode::OneVcpu => profile::ONE_VCPU_CALIBRATED,
    };
    let mismatch = profile::mismatch(host.as_ref(), reference);
    if let Some(reason) = &mismatch {
        notes.push(format!(
            "{reason}; the B0-normalised S9 and S13 ratios are UNKNOWN (benchmark/docs/BENCH.md section 3.10)"
        ));
    }
    profile::host_bound(&mut checks, mismatch.as_deref());
    checks.insert(0, profile::check(host.as_ref(), reference));
    checks.extend(rerun_checks);
    let mut summary: Vec<String> = checks.iter().map(Check::line).collect();
    summary.extend(failures.iter().map(|failure| format!("FAIL {failure}")));
    let above: Vec<String> = checks
        .iter()
        .filter(|check| check.verdict == "FAIL")
        .map(Check::line)
        .collect();
    failures.splice(0..0, above);
    checks.extend(gate_checks);
    checks.extend(report::budget_checks(budget_out, &BUDGETED));
    let conclusion = if !failures.is_empty() {
        Conclusion::Fail(failures.join("; "))
    } else {
        let unknown = match mode {
            Mode::Host => unknown_items(&checks),
            // 容器里 S16 的每操作 CPU 本来就不在这里判，只有换了宿主或核数而不可比的 B0 归一比值算未判定。
            Mode::OneVcpu => unknown_items(&checks)
                .into_iter()
                .filter(|name| verdict::HOST_NORMALISED.contains(&name.as_str()))
                .collect(),
        };
        if unknown.is_empty() {
            Conclusion::Pass
        } else {
            Conclusion::Unknown(unknown)
        }
    };
    Judged {
        notes,
        summary,
        report: Report { checks, failures },
        conclusion,
    }
}
