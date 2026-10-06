use super::verdict::{budgets, gates, judge, surfaces, Ratio, CEILINGS};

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
        ["B1", "B2", "B3", "F1"],
        "F1d 含 SQL 提交，不按 B0 归一"
    );
    assert!((ratios[0].value - 1.396e5 / 4.947e6).abs() < 1e-12);
    assert!((ratios[3].value - 1.396e5 / 2.306e5).abs() < 1e-12);
    assert!(
        gates("B1 4.947e6 tell/s\n").is_empty(),
        "no host reference, no ratio"
    );
}

#[test]
fn surface_ratios_come_from_the_single_process_control_summary() {
    let ratios = surfaces(SURFACES);
    assert_eq!(ratios.len(), 2);
    assert_eq!((ratios[0].name.as_str(), ratios[0].value), ("S1", 5.483));
    assert_eq!(ratios[0].basis, "tokio / kxed");
    assert_eq!((ratios[1].name.as_str(), ratios[1].value), ("S3", 1.007));
}

#[test]
fn a_ratio_equal_to_its_ceiling_passes_and_anything_above_or_missing_fails() {
    let ceilings = [("S1", 2.0), ("S3", 1.5)];
    let (passed, lines) = judge(&[ratio("S1", 2.0), ratio("S3", 1.5)], &ceilings);
    assert!(passed, "{lines:?}");
    let (passed, lines) = judge(&[ratio("S1", 2.0001), ratio("S3", 1.0)], &ceilings);
    assert!(!passed);
    assert!(lines[0].starts_with("FAIL S1"), "{lines:?}");
    let (passed, lines) = judge(&[ratio("S1", 1.0)], &ceilings);
    assert!(!passed);
    assert_eq!(lines[1], "FAIL S3 was not measured");
    let (passed, _) = judge(&[ratio("S1", f64::NAN), ratio("S3", 1.0)], &ceilings);
    assert!(!passed, "NaN never passes");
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
}

#[test]
fn every_ceiling_covers_a_metric_the_smoke_measures() {
    let measured = ["B1", "B2", "B3", "F1", "S1", "S3", "S5", "S7", "S10", "S15"];
    let names: Vec<_> = CEILINGS.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, measured);
    assert!(CEILINGS
        .iter()
        .all(|(_, ceiling)| ceiling.is_finite() && *ceiling > 0.0));
}
