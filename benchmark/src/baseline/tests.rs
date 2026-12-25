use super::{HostProfile, Metric, Report, compare, compare_files, tolerance};

fn host(product: &str, cpus: usize) -> HostProfile {
    HostProfile {
        os: "linux".to_string(),
        arch: "aarch64".to_string(),
        cpus,
        product: product.to_string(),
        launcher: "ssh".to_string(),
        workers: None,
    }
}

fn report(host: HostProfile, metrics: Vec<Metric>) -> Report {
    Report::new("kxed-gates", host, metrics).scope("backend", "sqlite")
}

fn failures(previous: Vec<Metric>, current: Vec<Metric>) -> Vec<String> {
    let reference = host("c7gd.medium", 1);
    compare(
        &report(reference.clone(), previous),
        &report(reference, current),
        0.10,
    )
    .unwrap()
    .failures
}

#[test]
fn higher_is_better_fails_below_the_tolerance_and_passes_at_its_edge() {
    let previous = vec![Metric::higher("B1", "ops/s", 100.0)];
    assert!(failures(previous.clone(), vec![Metric::higher("B1", "ops/s", 90.0)]).is_empty());
    let failed = failures(previous, vec![Metric::higher("B1", "ops/s", 89.0)]);
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert!(
        failed[0].starts_with("B1 89.000 ops/s vs baseline 100.000"),
        "{failed:?}"
    );
}

#[test]
fn lower_is_better_fails_above_the_tolerance() {
    let previous = vec![Metric::lower("S5 N1 axum/kxed", "ratio", 1.0)];
    assert!(
        failures(
            previous.clone(),
            vec![Metric::lower("S5 N1 axum/kxed", "ratio", 1.10)]
        )
        .is_empty()
    );
    assert_eq!(
        failures(
            previous,
            vec![Metric::lower("S5 N1 axum/kxed", "ratio", 1.11)]
        )
        .len(),
        1
    );
}

#[test]
fn info_metrics_never_fail() {
    let previous = vec![Metric::info("B4 latency_us", "us", 1.0)];
    assert!(failures(previous, vec![Metric::info("B4 latency_us", "us", 50.0)]).is_empty());
}

#[test]
fn a_different_tool_or_scope_is_an_error_not_a_comparison() {
    let reference = host("c7gd.medium", 1);
    let current = report(reference.clone(), Vec::new());
    let mut other_tool = current.clone();
    other_tool.tool = "kxed-surfaces".to_string();
    assert!(compare(&other_tool, &current, 0.10).is_err());
    let other_backend =
        Report::new("kxed-gates", reference, Vec::new()).scope("backend", "postgres");
    assert!(
        compare(&other_backend, &current, 0.10)
            .unwrap_err()
            .contains("scope")
    );
}

#[test]
fn a_different_host_judges_only_host_independent_metrics_and_never_passes() {
    let previous = report(
        host("c7gd.medium", 1),
        vec![
            Metric::higher("B1", "ops/s", 100.0),
            Metric::lower("S5 N1 axum/kxed", "ratio", 1.27).host_independent(),
        ],
    );
    let current = report(
        host("m7g.large", 2),
        vec![
            Metric::higher("B1", "ops/s", 10.0),
            Metric::lower("S5 N1 axum/kxed", "ratio", 2.0).host_independent(),
        ],
    );
    let comparison = compare(&previous, &current, 0.10).unwrap();
    assert!(
        comparison.lines[0].contains("\"verdict\":\"UNKNOWN\""),
        "{:?}",
        comparison.lines
    );
    assert!(
        comparison.lines[1].contains("\"verdict\":\"FAIL\""),
        "{:?}",
        comparison.lines
    );
    assert_eq!(comparison.failures.len(), 2, "{:?}", comparison.failures);
    assert!(comparison.failures[1].starts_with("baseline host differs:"));
}

#[test]
fn a_ratio_vs_kxed_regression_is_caught_on_any_host() {
    let previous = vec![Metric::lower("S5 N1 axum/kxed", "ratio", 1.27).host_independent()];
    assert_eq!(
        failures(
            previous.clone(),
            vec![Metric::lower("S5 N1 axum/kxed", "ratio", 2.0).host_independent()]
        )
        .len(),
        1
    );
    assert!(
        failures(
            previous,
            vec![Metric::lower("S5 N1 axum/kxed", "ratio", 1.30).host_independent()]
        )
        .is_empty()
    );
}

#[test]
fn metrics_missing_from_a_subset_run_are_information_only() {
    let previous = vec![
        Metric::higher("B1", "ops/s", 100.0),
        Metric::higher("B3", "ops/s", 100.0),
    ];
    let current = vec![Metric::higher("B1", "ops/s", 100.0)];
    assert!(failures(previous, current).is_empty());
}

#[test]
fn the_tolerance_is_fail_closed_outside_its_range() {
    assert_eq!(tolerance(None).unwrap(), 0.10);
    assert_eq!(tolerance(Some("0.2")).unwrap(), 0.2);
    for raw in ["0", "0.6", "abc"] {
        assert!(tolerance(Some(raw)).is_err(), "{raw} must be rejected");
    }
}

#[test]
fn a_recorded_report_reads_back_unchanged() {
    let original = report(
        host("c7gd.medium", 1).with_workers(host("c7gd.medium", 1)),
        vec![
            Metric::higher("B1", "ops/s", 1.5e6),
            Metric::info("B0", "round_trips/s", 3.0),
        ],
    );
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(
        file.path(),
        kxed::serde_json::to_string_pretty(&original).unwrap(),
    )
    .unwrap();
    let source = std::fs::read_to_string(file.path()).unwrap();
    let decoded: Report = kxed::serde_json::from_str(&source).unwrap();
    assert_eq!(decoded, original);
    assert!(source.contains("\"better\": \"higher\""), "{source}");
}

#[test]
fn saved_records_compare_offline_with_the_same_verdicts() {
    let write = |metrics| {
        let file = tempfile::NamedTempFile::new().unwrap();
        let encoded = kxed::serde_json::to_string(&report(host("c7gd.medium", 1), metrics));
        std::fs::write(file.path(), encoded.unwrap()).unwrap();
        file
    };
    let old = write(vec![
        Metric::higher("B1", "ops/s", 100.0),
        Metric::lower("B2", "us", 10.0),
    ]);
    let new = write(vec![
        Metric::higher("B1", "ops/s", 85.0),
        Metric::lower("B2", "us", 10.5),
    ]);
    let comparison = compare_files(old.path(), new.path(), 0.10).unwrap();
    assert_eq!(comparison.failures.len(), 1, "{:?}", comparison.failures);
    assert!(
        comparison.failures[0].starts_with("B1 85.000"),
        "{:?}",
        comparison.failures
    );
    assert!(
        comparison
            .lines
            .iter()
            .any(|line| line.contains("\"ratio\":0.85")),
        "{:?}",
        comparison.lines
    );
    assert!(
        compare_files(old.path(), new.path(), 0.20)
            .unwrap()
            .failures
            .is_empty()
    );

    let missing = old.path().with_extension("missing");
    assert!(
        compare_files(&missing, new.path(), 0.10)
            .unwrap_err()
            .contains("could not read")
    );
    std::fs::write(new.path(), "{}").unwrap();
    assert!(
        compare_files(old.path(), new.path(), 0.10)
            .unwrap_err()
            .contains("is not a baseline record")
    );
}
