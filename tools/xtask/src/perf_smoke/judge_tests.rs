//! 「已知回退仍判 FAIL」的反例：把 S16 预算、过载恢复与 F2 cancel 的稳定回退注入样本输出，走与真实运行相同的判定。

use super::judge::{Conclusion, Judged, Measured, Run, judge};
use super::launcher::Mode;
use super::verdict::ONE_VCPU_CEILINGS;

const GATES: &str = "B0 host_round_trip=1.396e5/s latency=7.2us INFO-only bare-tokio-baseline
B1 4.947e6 tell/s
B2 1.045e5 ask/s
B3 2.236e6 tell/s
F1 storage=memory immediate_tasks=8192 rate=2.306e5/s
F1d storage=sqlite-file synchronous=FULL immediate_tasks=8192 rate=4.719e3/s
F2 delayed_tasks=4096 admit=5.120e3/s cancel=4.505e3/s due_latency=1800.0us
";

const CHANNEL: &str = r#"CHANNEL_SAMPLE {"mode":"tcp","payload_bytes":16384,"window":32,"repetition":1,"round_trips_per_second":88000.0}
CHANNEL_SAMPLE {"mode":"fabric","payload_bytes":16384,"window":32,"repetition":1,"round_trips_per_second":56000.0}
"#;

const SURFACES: &str = r#"SURFACES_HOST {"arch":"aarch64","cpus":18,"launcher":"local","os":"macos","product":"Mac17,6"}
SURFACE_SUMMARY {"median_ops_per_second":2866635.7,"mode":"tokio","n":1,"ratio_vs_kxed":5.483,"surface":"S1"}
SURFACE_SUMMARY {"median_ops_per_second":90000.0,"mode":"tcp","n":1,"ratio_vs_kxed":0.663,"surface":"S2"}
SURFACE_SUMMARY {"median_ops_per_second":108655.6,"mode":"axum","n":1,"ratio_vs_kxed":1.007,"surface":"S3"}
SURFACE_SUMMARY {"median_ops_per_second":98000.0,"mode":"secured","n":1,"ratio_vs_kxed":0.9,"surface":"S3"}
SURFACE_SUMMARY {"median_ops_per_second":137700.0,"mode":"plain","n":1,"ratio_vs_kxed":1.059,"surface":"S4"}
SURFACE_SUMMARY {"median_ops_per_second":120000.0,"mode":"secured","n":1,"ratio_vs_kxed":0.92,"surface":"S4"}
SURFACE_SUMMARY {"median_ops_per_second":160000.0,"mode":"axum","n":1,"ratio_vs_kxed":1.124,"surface":"S5"}
SURFACE_SUMMARY {"median_ops_per_second":90000.0,"mode":"axum","n":1,"ratio_vs_kxed":1.147,"surface":"S7"}
SURFACE_SUMMARY {"median_ops_per_second":95100.0,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"surface":"S9"}
SURFACE_SUMMARY {"median_ops_per_second":900000.0,"mode":"tokio","n":1,"ratio_vs_kxed":1.231,"surface":"S10"}
SURFACE_SUMMARY {"median_ops_per_second":476800.0,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"surface":"S13"}
SURFACE_SUMMARY {"median_ops_per_second":3000000.0,"mode":"tokio","n":1,"ratio_vs_kxed":2.721,"surface":"S15"}
SURFACE_SUMMARY {"median_ops_per_second":120000.0,"mode":"axum","n":1,"ratio_vs_kxed":1.090,"surface":"S25"}
"#;

/// `03319be9` 一级的 S16 回退，首轮与复跑都超出 72.6µs 的预算。
const S16_OVERRUN: &str = "S16 cpu_us_per_op median 86.6 exceeds the 72.6 ceiling";
/// 撤负载后的恢复吞吐稳定低于容量的 80%。
const S5_RECOVERY: &str =
    "S5 overload: median recovery 100000/s stayed below 80% of capacity 147232/s";
const F2_CANCEL: &str = "FAIL_RATE delayed Task cancel 988/s < 1000\n";

fn passing_gates() -> Run {
    (true, format!("{GATES}GATES PASS\n"))
}

fn slow_cancel_gates() -> Run {
    (false, format!("{GATES}{F2_CANCEL}"))
}

/// 一次 `kxed-surfaces` 的输出：S16 每操作 CPU 取 `cpu`，`failures` 是 `SURFACE_FAIL` 行。
fn surfaces(cpu: f64, failures: &[&str]) -> Run {
    let verdict = if cpu > 72.6 { "FAIL" } else { "PASS" };
    let mut out = format!(
        "{SURFACES}SURFACE_BUDGET {{\"surface\":\"S16\",\"key\":\"cpu_us_per_op\",\"median\":{cpu},\"ceiling\":72.6,\"verdict\":\"{verdict}\"}}\n\
         SURFACE_BUDGET {{\"surface\":\"S16\",\"key\":\"morph_bytes_per_event\",\"median\":325.0,\"ceiling\":359.0,\"verdict\":\"PASS\"}}\n"
    );
    for failure in failures {
        out.push_str(&format!("SURFACE_FAIL {failure}\n"));
    }
    if failures.is_empty() {
        out.push_str("SURFACES PASS\n");
    }
    (failures.is_empty(), out)
}

fn run(gates: Vec<Run>, surfaces: Run, rerun: Option<Run>) -> Judged {
    let measured = Measured {
        gates,
        channel: (true, CHANNEL.to_owned()),
        surfaces,
        rerun,
    };
    judge(&measured, &Mode::Host)
}

fn rerun_line<'a>(judged: &'a Judged, surface: &str) -> &'a str {
    let prefix = format!("INFO rerun {surface} ");
    judged
        .summary
        .iter()
        .find(|line| line.starts_with(&prefix))
        .unwrap_or_else(|| panic!("no `{prefix}` line in {:?}", judged.summary))
}

fn failure(judged: &Judged) -> &str {
    match &judged.conclusion {
        Conclusion::Fail(summary) => summary.as_str(),
        other => panic!("expected FAIL, got {other:?}: {:?}", judged.summary),
    }
}

#[test]
fn the_clean_sample_passes_so_each_counterexample_fails_only_for_its_regression() {
    let judged = run(vec![passing_gates(); 3], surfaces(62.0, &[]), None);
    assert_eq!(judged.conclusion, Conclusion::Pass, "{:?}", judged.summary);
    assert!(judged.notes.is_empty(), "{:?}", judged.notes);
}

#[test]
fn an_s16_budget_overrun_that_repeats_on_the_rerun_fails_and_records_the_rerun() {
    let judged = run(
        vec![passing_gates(); 3],
        surfaces(86.6, &[S16_OVERRUN]),
        Some(surfaces(86.6, &[S16_OVERRUN])),
    );
    let summary = failure(&judged);
    assert!(
        summary.contains("S16 budget cpu_us_per_op is FAIL"),
        "{summary}"
    );
    assert!(
        summary.contains("kxed-surfaces did not print SURFACES PASS"),
        "{summary}"
    );
    assert!(rerun_line(&judged, "S16").contains("median 86.6 exceeds"));
    let budget = judged
        .report
        .checks
        .iter()
        .find(|check| check.name == "S16 cpu_us_per_op")
        .expect("the budget row comes from the rerun");
    assert_eq!(
        (budget.verdict, budget.measured.as_str()),
        ("FAIL", "86.60")
    );
}

/// 对照：首轮超限、复跑回到预算内是主机瞬时负载，判 PASS，记录里仍看得出这次 PASS 来自复跑。
#[test]
fn a_budget_overrun_that_clears_on_the_rerun_passes_with_the_rerun_line_kept() {
    let judged = run(
        vec![passing_gates(); 3],
        surfaces(86.6, &[S16_OVERRUN]),
        Some(surfaces(62.0, &[])),
    );
    assert_eq!(judged.conclusion, Conclusion::Pass, "{:?}", judged.summary);
    assert!(rerun_line(&judged, "S16").contains("median 86.6 exceeds"));
    assert!(
        judged
            .report
            .checks
            .iter()
            .any(|check| check.name == "rerun S16")
    );
}

#[test]
fn an_overload_recovery_regression_that_repeats_on_the_rerun_fails() {
    let judged = run(
        vec![passing_gates(); 3],
        surfaces(62.0, &[S5_RECOVERY]),
        Some(surfaces(62.0, &[S5_RECOVERY])),
    );
    let summary = failure(&judged);
    assert!(
        summary.contains("kxed-surfaces did not print SURFACES PASS"),
        "{summary}"
    );
    assert!(rerun_line(&judged, "S5").contains("stayed below 80% of capacity"));
    let budget = judged
        .report
        .checks
        .iter()
        .find(|check| check.name == "S16 cpu_us_per_op")
        .expect("S16 was not rerun, its budget row comes from the first run");
    assert_eq!(budget.verdict, "PASS");
}

#[test]
fn a_stable_f2_cancel_regression_fails_every_gate_run_and_the_smoke() {
    let judged = run(vec![slow_cancel_gates(); 3], surfaces(62.0, &[]), None);
    let summary = failure(&judged);
    assert!(
        summary.contains("missed a rate floor in 3 of 3 runs"),
        "{summary}"
    );
    let rate_rows = judged
        .report
        .checks
        .iter()
        .filter(|check| check.name.starts_with("kxed-gates run "))
        .filter(|check| check.verdict == "FAIL" && check.measured.starts_with("FAIL_RATE "))
        .count();
    assert_eq!(rate_rows, 3);
}

/// 多数表决只放过一次偶然过线：3 次中 2 次失败仍判 FAIL，1 次失败判 PASS 并留下说明。
#[test]
fn the_majority_vote_only_forgives_a_single_slow_gate_run() {
    let twice = run(
        vec![slow_cancel_gates(), passing_gates(), slow_cancel_gates()],
        surfaces(62.0, &[]),
        None,
    );
    assert!(failure(&twice).contains("missed a rate floor in 2 of 3 runs"));
    let once = run(
        vec![passing_gates(), slow_cancel_gates(), passing_gates()],
        surfaces(62.0, &[]),
        None,
    );
    assert_eq!(once.conclusion, Conclusion::Pass, "{:?}", once.summary);
    assert!(
        once.notes
            .iter()
            .any(|note| note.contains("in 1 of 3 runs"))
    );
}

const MAC_HOST: &str = r#"SURFACES_HOST {"arch":"aarch64","cpus":18,"launcher":"local","os":"macos","product":"Mac17,6"}"#;
const CONTAINER_HOST: &str = r#"SURFACES_HOST {"arch":"aarch64","cpus":1,"launcher":"local","os":"linux","product":"unknown"}"#;
/// 1 vCPU 里 S15 的对照比 18 核低得多，样本取容器量级。
const CONTAINER_S15: &str = r#""ratio_vs_kxed":1.2,"surface":"S15""#;

fn in_container(host: &str, s15: &str) -> Judged {
    let (ok, out) = surfaces(62.0, &[]);
    let out = out
        .replace(MAC_HOST, host)
        .replace(r#""ratio_vs_kxed":2.721,"surface":"S15""#, s15);
    let measured = Measured {
        gates: vec![slow_cancel_gates(); 3],
        channel: (true, CHANNEL.to_owned()),
        surfaces: (ok, out),
        rerun: None,
    };
    judge(&measured, &Mode::OneVcpu)
}

/// 容器里速率门槛全部不过也只记 INFO，比值在 `ONE_VCPU_CEILINGS` 内判 PASS。
#[test]
fn the_one_vcpu_container_judges_its_own_ceilings() {
    let judged = in_container(CONTAINER_HOST, CONTAINER_S15);
    assert_eq!(judged.conclusion, Conclusion::Pass, "{:?}", judged.summary);
    assert!(!ONE_VCPU_CEILINGS.is_empty());
    for (name, _) in ONE_VCPU_CEILINGS {
        let check = judged
            .report
            .checks
            .iter()
            .find(|check| check.name == *name)
            .unwrap_or_else(|| panic!("no {name} row in {:?}", judged.summary));
        assert_eq!(check.verdict, "PASS", "{}", check.line());
    }
}

#[test]
fn a_one_vcpu_ratio_above_its_ceiling_fails() {
    let judged = in_container(CONTAINER_HOST, r#""ratio_vs_kxed":9.0,"surface":"S15""#);
    assert!(
        failure(&judged).contains("FAIL S15 "),
        "{:?}",
        judged.summary
    );
}

/// 18 核主机上的同一组输出不是容器画像，B0 归一的 S9、S13 不判定。
#[test]
fn a_one_vcpu_run_outside_the_container_profile_leaves_s9_and_s13_unknown() {
    let judged = in_container(MAC_HOST, CONTAINER_S15);
    assert_eq!(
        judged.conclusion,
        Conclusion::Unknown(vec!["S9".to_owned(), "S13".to_owned()]),
        "{:?}",
        judged.summary
    );
}
