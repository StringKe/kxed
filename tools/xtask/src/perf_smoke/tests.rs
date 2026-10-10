use super::report::{budget_checks, gate_check, gate_run, rerun_checks, GateRun};
use super::verdict::{
    budgets, channel, gates, host_normalised, host_rate, judge, majority_passed, medians,
    retriable_surfaces, surfaces, Ratio, CEILINGS,
};

#[test]
fn absolute_gate_floors_pass_when_most_runs_pass() {
    assert!(majority_passed(0, 3));
    assert!(majority_passed(1, 3));
    assert!(!majority_passed(2, 3));
    assert!(!majority_passed(1, 1));
}

#[test]
fn only_rate_floor_failures_are_left_to_the_majority_vote() {
    assert_eq!(gate_run(true, GATES), GateRun::Passed);
    let slow = "B1 1e5 tell/s\nFAIL_RATE delayed Task cancel 988/s < 1000\n";
    assert_eq!(
        gate_run(false, slow),
        GateRun::RateOnly(vec!["delayed Task cancel 988/s < 1000".into()])
    );
    let broken = format!(
        "{slow}FAIL_CONTRACT framework measurement failed: cancelled delayed Task executed\n"
    );
    assert_eq!(
        gate_run(false, &broken),
        GateRun::Contract(vec![
            "framework measurement failed: cancelled delayed Task executed".into()
        ])
    );
    for unexplained in [(false, ""), (true, "B1 1e5 tell/s\n")] {
        assert!(
            matches!(gate_run(unexplained.0, unexplained.1), GateRun::Contract(_)),
            "a failure without a FAIL_RATE line is never voted away: {unexplained:?}"
        );
    }
    let check = gate_check(2, &gate_run(false, &broken), true);
    assert_eq!(
        (check.verdict, check.name.as_str()),
        ("FAIL", "kxed-gates run 2")
    );
    assert!(check.measured.starts_with("FAIL_CONTRACT "), "{check:?}");
}

const GATES: &str = "B0 host_round_trip=1.396e5/s latency=7.2us INFO-only bare-tokio-baseline
B1 4.947e6 tell/s
B2 1.045e5 ask/s
B3 2.236e6 tell/s
B4 observed=true accepted=255 latency=0.1us
F1 storage=memory immediate_tasks=8192 rate=2.306e5/s
F1d storage=sqlite-file synchronous=FULL immediate_tasks=8192 rate=4.719e3/s
GATES PASS
";

const SURFACES: &str = r#"SURFACES_CONFIG ns=[1] repetitions=3 warmup_ms=300 window_ms=2000 launcher=local launcher_settings=null
SURFACE_SUMMARY {"median_ops_per_second":522806.2,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S1"}
SURFACE_SUMMARY {"median_ops_per_second":2866635.7,"mode":"tokio","n":1,"ratio_vs_kxed":5.483,"ratio_vs_n1":1.0,"surface":"S1"}
SURFACE_OVERLOAD {"capacity_ops_per_second":522806.2,"surface":"S1"}
SURFACE_SUMMARY {"median_ops_per_second":108655.6,"mode":"axum","n":1,"ratio_vs_kxed":1.007,"ratio_vs_n1":1.0,"surface":"S3"}
SURFACE_SUMMARY {"median_ops_per_second":99.0,"mode":"axum","n":10,"ratio_vs_kxed":0.5,"ratio_vs_n1":9.0,"surface":"S3"}
SURFACE_SUMMARY {"median_ops_per_second":120000.0,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S4"}
SURFACE_SUMMARY {"median_ops_per_second":131000.0,"mode":"jwt","n":1,"ratio_vs_kxed":1.092,"ratio_vs_n1":1.0,"surface":"S4"}
SURFACE_SUMMARY {"median_ops_per_second":137700.0,"mode":"plain","n":1,"ratio_vs_kxed":1.147,"ratio_vs_n1":1.0,"surface":"S4"}
SURFACE_SUMMARY {"median_ops_per_second":95100.0,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S9"}
SURFACE_SUMMARY {"median_ops_per_second":476800.0,"mode":"kxed","n":1,"ratio_vs_kxed":1.0,"ratio_vs_n1":1.0,"surface":"S13"}
SURFACE_SUMMARY {"median_ops_per_second":4000000.0,"mode":"kxed","n":10,"ratio_vs_kxed":1.0,"ratio_vs_n1":8.4,"surface":"S13"}
SURFACES PASS
"#;

fn ratio(name: &str, value: f64) -> Ratio {
    Ratio {
        name: name.into(),
        value,
        basis: "control / kxed".into(),
    }
}

#[test]
fn gate_rates_are_normalised_by_the_bare_tokio_round_trip_of_the_same_run() {
    let ratios = gates(GATES);
    let names: Vec<_> = ratios.iter().map(|ratio| ratio.name.as_str()).collect();
    assert_eq!(
        names,
        ["B1", "B2", "B3", "F1", "F1d"],
        "F1d 含 SQL 提交，按同轮 F1 归一而不是 B0"
    );
    assert!((ratios[0].value - 1.396e5 / 4.947e6).abs() < 1e-12);
    assert!((ratios[3].value - 1.396e5 / 2.306e5).abs() < 1e-12);
    assert!((ratios[4].value - 2.306e5 / 4.719e3).abs() < 1e-9);
    assert_eq!(ratios[4].basis, "F1 memory Task / F1d SQLite Task");
    assert!(
        gates("B1 4.947e6 tell/s\n").is_empty(),
        "no host reference, no ratio"
    );
}

#[test]
fn surface_ratios_come_from_the_single_process_control_summary() {
    let ratios = surfaces(SURFACES);
    let rows: Vec<_> = ratios
        .iter()
        .map(|ratio| (ratio.name.as_str(), ratio.value))
        .collect();
    assert_eq!(
        rows,
        [
            ("S1", 5.483),
            ("S3", 1.007),
            ("S4-jwt", 1.092),
            ("S4-plain", 1.147)
        ],
        "S4 有两个对照，各自命名后 S4-plain 不会被 jwt 遮蔽"
    );
    assert_eq!(ratios[0].basis, "tokio / kxed");
    assert_eq!(ratios[3].basis, "plain / kxed");
    let checks = judge(&ratios, &[("S4-plain", 1.15)]);
    assert_eq!(checks[0].measured, "1.1470");
}

#[test]
fn surfaces_without_a_control_are_normalised_by_the_median_b0_of_the_gate_runs() {
    let hosts = [1.343e5, 1.484e5, 1.459e5]
        .into_iter()
        .chain(host_rate(GATES))
        .collect::<Vec<_>>();
    assert_eq!(host_rate(GATES), Some(1.396e5));
    let ratios = host_normalised(hosts, SURFACES);
    let names: Vec<_> = ratios.iter().map(|ratio| ratio.name.as_str()).collect();
    assert_eq!(
        names,
        ["S9", "S13"],
        "只取 N=1 的 kxed，S1 等有对照的面不归一：{ratios:?}"
    );
    assert!((ratios[0].value - 1.459e5 / 95_100.0).abs() < 1e-12);
    assert_eq!(ratios[0].basis, "B0 host round trip / S9 kxed");
    assert!((ratios[1].value - 1.459e5 / 476_800.0).abs() < 1e-12);
    assert_eq!(ratios[1].basis, "B0 host round trip / S13 kxed");
    assert!(host_normalised(Vec::new(), SURFACES).is_empty());
    assert!(host_rate("B1 4.947e6 tell/s\n").is_none());
}

#[test]
fn a_ratio_equal_to_its_ceiling_passes_and_anything_above_or_missing_fails() {
    let ceilings = [("S1", 2.0), ("S3", 1.5)];
    let passed = |checks: &[super::Check]| checks.iter().all(|check| check.verdict == "PASS");
    let checks = judge(&[ratio("S1", 2.0), ratio("S3", 1.5)], &ceilings);
    assert!(passed(&checks), "{checks:?}");
    assert_eq!(checks[0].line(), "PASS S1 control / kxed = 2.0000 <= 2");
    let checks = judge(&[ratio("S1", 2.0001), ratio("S3", 1.0)], &ceilings);
    assert!(!passed(&checks));
    assert_eq!(checks[0].line(), "FAIL S1 control / kxed = 2.0001 > 2");
    assert_eq!(
        (checks[0].measured.as_str(), checks[0].limit.as_str()),
        ("2.0001", "2")
    );
    let checks = judge(&[ratio("S1", 1.0)], &ceilings);
    assert!(!passed(&checks));
    assert_eq!(checks[1].line(), "FAIL S3 was not measured");
    let checks = judge(&[ratio("S1", f64::NAN), ratio("S3", 1.0)], &ceilings);
    assert!(!passed(&checks), "NaN never passes");
}

#[test]
fn budgeted_surfaces_need_every_budget_line_to_pass() {
    let pass = r#"SURFACE_BUDGET {"surface":"S16","key":"cpu_us_per_op","median":9.0,"ceiling":20.0,"verdict":"PASS"}
SURFACE_BUDGET {"surface":"S16","key":"morph_bytes_per_event","median":325.0,"ceiling":358.0,"verdict":"PASS"}
SURFACE_BUDGET {"surface":"S24","key":"sort_bytes","median":1.0,"ceiling":0.5,"verdict":"FAIL"}
"#;
    assert!(budgets(pass, &["S16"]).is_empty());
    let unknown = pass.replacen(r#""verdict":"PASS""#, r#""verdict":"UNKNOWN""#, 1);
    assert!(budgets(&unknown, &["S16"]).is_empty());
    let failed = pass.replacen(r#""verdict":"PASS""#, r#""verdict":"FAIL""#, 1);
    assert_eq!(
        budgets(&failed, &["S16"]),
        ["S16 budget cpu_us_per_op is FAIL"]
    );
    assert_eq!(
        budgets(SURFACES, &["S16"]),
        ["S16 reported no SURFACE_BUDGET"]
    );
    let checks = budget_checks(&unknown, &["S16"]);
    let rows: Vec<_> = checks
        .iter()
        .map(|check| {
            (
                check.verdict,
                check.name.as_str(),
                check.measured.as_str(),
                check.limit.as_str(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("UNKNOWN", "S16 cpu_us_per_op", "9.00", "20.00"),
            ("PASS", "S16 morph_bytes_per_event", "325.00", "358.00")
        ]
    );
    assert_eq!(budget_checks(SURFACES, &["S16"])[0].verdict, "FAIL");
}

#[test]
fn only_budget_and_overload_recovery_failures_are_worth_a_rerun_of_their_surfaces() {
    let budget = "SURFACE_FAIL S16 cpu_us_per_op median 75.1 exceeds the 75.0 ceiling\n";
    let overload = "SURFACE_FAIL S5 overload: median recovery 113518/s stayed below 80% of capacity 147232/s\n";
    assert_eq!(
        retriable_surfaces(budget, &["S16"]),
        Some(vec!["S16".to_owned()])
    );
    assert_eq!(
        retriable_surfaces(&format!("{budget}{overload}{overload}"), &["S16"]),
        Some(vec!["S16".to_owned(), "S5".to_owned()])
    );
    let mixed = format!("{overload}SURFACE_FAIL S3 setup: refused\n");
    assert_eq!(retriable_surfaces(&mixed, &["S16"]), None);
    assert_eq!(retriable_surfaces("SURFACE_FAIL S160 x\n", &["S16"]), None);
    for not_noise in [
        "SURFACE_FAIL S16 n=1 mode=kxed rep=2: errors=3 rejected=0\n",
        "SURFACE_FAIL S16 setup: connection refused\n",
        "SURFACE_FAIL S16 overload rep=1: 2 errors\n",
        "SURFACE_FAIL S16 did not report cpu_us_per_op in every n=1 run\n",
        "SURFACE_FAIL S16 overload: median goodput 900/s fell below half of capacity 2000/s\n",
        "SURFACE_FAIL S5 cpu_us_per_op median 75.1 exceeds the 75.0 ceiling\n",
    ] {
        assert_eq!(
            retriable_surfaces(&format!("{budget}{not_noise}"), &["S16"]),
            None,
            "{not_noise}"
        );
    }
    assert_eq!(
        retriable_surfaces(SURFACES, &["S16"]),
        None,
        "no failure, nothing to rerun"
    );
}

#[test]
fn a_rerun_is_recorded_with_the_first_run_failure_of_each_surface() {
    let first = "SURFACE_FAIL S16 cpu_us_per_op median 75.1 exceeds the 75.0 ceiling\nSURFACE_FAIL S5 overload: median recovery 113518/s stayed below 80% of capacity 147232/s\nSURFACE_FAIL S5 overload: median recovery 90000/s stayed below 80% of capacity 147232/s\n";
    let rerun = retriable_surfaces(first, &["S16"]).expect("both failures are retriable");
    let rows = rerun_checks(first, &rerun);
    let lines: Vec<_> = rows
        .iter()
        .map(|check| (check.verdict, check.name.as_str(), check.measured.as_str()))
        .collect();
    assert_eq!(
        lines,
        [
            ("INFO", "rerun S16", "cpu_us_per_op median 75.1 exceeds the 75.0 ceiling"),
            ("INFO", "rerun S5", "overload: median recovery 113518/s stayed below 80% of capacity 147232/s; overload: median recovery 90000/s stayed below 80% of capacity 147232/s"),
        ]
    );
    assert!(
        rows[1].line().starts_with("INFO rerun S5 "),
        "{}",
        rows[1].line()
    );
    assert!(rerun_checks(SURFACES, &[]).is_empty());
}

#[test]
fn repeated_gate_runs_are_judged_by_the_median_of_each_ratio() {
    let runs = [0.0291, 0.0315, 0.0239]
        .into_iter()
        .map(|value| ratio("B1", value))
        .chain([ratio("B2", 1.3), ratio("B2", 1.1)]);
    let merged = medians(runs.collect());
    assert_eq!(merged.len(), 2);
    assert_eq!((merged[0].name.as_str(), merged[0].value), ("B1", 0.0291));
    assert_eq!(merged[0].basis, "control / kxed");
    assert_eq!((merged[1].name.as_str(), merged[1].value), ("B2", 1.3));
}

const CHANNEL: &str = r#"CHANNEL_CONFIG pid=1 runtime_threads=1 payload_bytes=64,1024,16384 windows=1,32,256 duration_ms=500 repetitions=3 tcp_nodelay=true
CHANNEL_SAMPLE {"mode":"tcp","payload_bytes":16384,"window":32,"repetition":1,"round_trips_per_second":88000.0}
CHANNEL_SAMPLE {"mode":"fabric","payload_bytes":16384,"window":32,"repetition":1,"round_trips_per_second":56000.0}
CHANNEL_SAMPLE {"mode":"fabric","payload_bytes":16384,"window":32,"repetition":2,"round_trips_per_second":55000.0}
CHANNEL_SAMPLE {"mode":"tcp","payload_bytes":16384,"window":32,"repetition":2,"round_trips_per_second":86000.0}
CHANNEL_SAMPLE {"mode":"tcp","payload_bytes":16384,"window":32,"repetition":3,"round_trips_per_second":99000.0}
CHANNEL_SAMPLE {"mode":"fabric","payload_bytes":16384,"window":32,"repetition":3,"round_trips_per_second":10000.0}
CHANNEL_SAMPLE {"mode":"fabric","payload_bytes":64,"window":32,"repetition":1,"round_trips_per_second":1.0}
"#;

#[test]
fn channel_ratio_is_the_median_tcp_rate_over_the_median_fabric_rate_at_16kib() {
    let ratios = channel(CHANNEL);
    assert_eq!(ratios.len(), 1);
    assert_eq!(ratios[0].name, "S2-16K");
    assert!((ratios[0].value - 88_000.0 / 55_000.0).abs() < 1e-12);
    let tcp_only: String = CHANNEL
        .lines()
        .filter(|line| !line.contains("\"fabric\""))
        .map(|line| format!("{line}\n"))
        .collect();
    assert!(channel(&tcp_only).is_empty(), "缺一种 mode 时不产生比值");
}

#[test]
fn every_ceiling_covers_a_metric_the_smoke_measures() {
    let measured = [
        "B1", "B2", "B3", "F1", "F1d", "S2-16K", "S1", "S2", "S3", "S4-plain", "S5", "S7", "S9",
        "S10", "S13", "S15", "S25",
    ];
    let names: Vec<_> = CEILINGS.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, measured);
    assert!(CEILINGS
        .iter()
        .all(|(_, ceiling)| ceiling.is_finite() && *ceiling > 0.0));
}

/// 上限至少比已知单次样本高 10%，校准主机上 B0 的单次波动不会让冒烟误报。
const SAMPLE_MARGIN: f64 = 1.1;
/// 各项取校准、verify-all 与锚点对照记录里已知的单次最大值：S3 1.6169 来自 `ce0ccf10` 校准的负载离群，
/// S2-16K、S15、S25 与 S10 1.5966 来自 `0c223554` 锚点对照的 HEAD，S9 2.3673 是锚点 `87ebe624` 第 4 轮按单次 B0 归一的样本；
/// 同一对照第 6 轮 S10 的 2.5898 是 tokio 对照翻倍、kxed 不慢的离群，不收为样本（`docs/BENCH.md` 第 3.10 节）。
#[test]
fn known_single_run_samples_under_host_load_stay_ten_percent_below_the_ceilings() {
    let samples = [
        ("B1", 0.0367),
        ("B2", 1.4751),
        ("B3", 0.0722),
        ("F1", 0.7204),
        ("F1d", 66.8468),
        ("S2-16K", 1.9410),
        ("S1", 6.5792),
        ("S2", 1.0764),
        ("S3", 1.6169),
        ("S4-plain", 1.301),
        ("S5", 1.2423),
        ("S7", 1.1472),
        ("S9", 2.3673),
        ("S10", 1.5966),
        ("S13", 0.3147),
        ("S15", 3.3294),
        ("S25", 1.3822),
    ];
    let ratios: Vec<_> = samples
        .iter()
        .map(|(name, value)| ratio(name, *value * SAMPLE_MARGIN))
        .collect();
    let failed: Vec<_> = judge(&ratios, CEILINGS)
        .into_iter()
        .filter(|check| check.verdict != "PASS")
        .map(|check| check.line())
        .collect();
    assert!(failed.is_empty(), "{failed:?}");
}
