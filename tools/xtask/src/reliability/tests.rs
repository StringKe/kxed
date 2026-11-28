use super::resident::resident_evidence;
use super::{select, steps, summarize};
use crate::support::evidence::Evidence;
use std::time::Duration;

#[test]
fn a_clean_resident_run_is_evidence() {
    let output = "R0 steady ok\nR10 partition owner=1 ok\nRESIDENT PASS\n";
    assert_eq!(resident_evidence(true, output).unwrap(), Evidence::Pass);
}

#[test]
fn a_skipped_partition_is_unknown_and_keeps_the_reason() {
    let output = "R10 partition=SKIP reason=\"local instances share one network namespace\"\nRESIDENT PASS\n";
    let Evidence::Unknown(reason) = resident_evidence(true, output).unwrap() else {
        panic!("a skipped partition must not be PASS");
    };
    assert!(
        reason.contains("local instances share one network namespace"),
        "{reason}"
    );
}

#[test]
fn a_skipped_readiness_assertion_is_unknown() {
    let output =
        "R6 readyz=SKIP grace=30s set KXED_BENCH_RESIDENT_READYZ=1 to assert\nRESIDENT PASS\n";
    let Evidence::Unknown(reason) = resident_evidence(true, output).unwrap() else {
        panic!("a skipped readiness assertion must not be PASS");
    };
    assert!(reason.contains("R6 readyz=SKIP"), "{reason}");
    let asserted = "R6 readyz=503 readiness=0 after=30s\nRESIDENT PASS\n";
    assert_eq!(resident_evidence(true, asserted).unwrap(), Evidence::Pass);
}

#[test]
fn a_failed_or_unconfirmed_resident_run_is_an_error() {
    assert!(resident_evidence(false, "RESIDENT PASS\n").is_err());
    assert!(resident_evidence(true, "R0 steady ok\n").is_err());
}

#[test]
fn a_task_partition_run_needs_its_pass_line_and_a_skip_is_unknown() {
    use super::task::task_evidence;
    let passed =
        "TASK_PARTITION {\"mode\":\"normal\"}\nTASK_PARTITION healed=true\nTASK_PARTITION PASS\n";
    assert_eq!(
        task_evidence("TASK_PARTITION", true, passed).unwrap(),
        Evidence::Pass
    );
    let skipped = "TASK_PARTITION=SKIP reason=\"local instances share one network namespace\"\n";
    assert!(matches!(
        task_evidence("TASK_PARTITION", true, skipped).unwrap(),
        Evidence::Unknown(_)
    ));
    assert!(task_evidence("TASK_PARTITION", false, passed).is_err());
    assert!(task_evidence("TASK_PARTITION", true, "TASK_CLUSTER {}\n").is_err());
    let datasource = "TASK_DATASOURCE_PARTITION {}\nTASK_DATASOURCE_PARTITION healed=true\nTASK_DATASOURCE_PARTITION PASS\n";
    assert_eq!(
        task_evidence("TASK_DATASOURCE_PARTITION", true, datasource).unwrap(),
        Evidence::Pass
    );
    assert!(task_evidence("TASK_DATASOURCE_PARTITION", true, passed).is_err());
    let skipped = "TASK_DATASOURCE_PARTITION=SKIP reason=\"needs the docker launcher\"\n";
    assert!(matches!(
        task_evidence("TASK_DATASOURCE_PARTITION", true, skipped).unwrap(),
        Evidence::Unknown(_)
    ));
}

#[test]
fn the_freeze_check_compiles_lints_and_runs_both_copies() {
    use super::freeze::CHECKS;
    let commands: Vec<String> = CHECKS.iter().map(|args| args.join(" ")).collect();
    assert_eq!(
        commands,
        [
            "clippy --locked -p kxed --features testing --lib --tests -- -D warnings",
            "nextest run --locked -p kxed --features testing --lib -E test(/testing::freeze/)",
            "test --locked -p xtask freeze",
        ]
    );
    if !cfg!(target_os = "linux") {
        assert!(matches!(
            super::freeze::evidence().unwrap(),
            Evidence::Unknown(_)
        ));
    }
}

fn outcome(
    name: &'static str,
    result: anyhow::Result<Evidence>,
) -> (&'static str, Duration, anyhow::Result<Evidence>) {
    (name, Duration::from_secs(1), result)
}

#[test]
fn unknown_steps_make_the_aggregate_incomplete_and_failures_fail_it() {
    let incomplete = summarize(&[
        outcome("a", Ok(Evidence::Pass)),
        outcome("b", Ok(Evidence::Unknown("needs root".into()))),
        outcome("c", Ok(Evidence::Pass)),
    ])
    .unwrap_err();
    assert!(
        incomplete
            .to_string()
            .starts_with("reliability incomplete: b (needs root)"),
        "{incomplete}"
    );
    let failed = summarize(&[
        outcome("a", Ok(Evidence::Unknown("x".into()))),
        outcome("b", Err(anyhow::anyhow!("broke"))),
    ])
    .unwrap_err();
    assert_eq!(failed.to_string(), "reliability failed: b");
    assert!(summarize(&[
        outcome("a", Ok(Evidence::Pass)),
        outcome("b", Ok(Evidence::Pass))
    ])
    .is_ok());
}

#[test]
fn only_selects_one_known_step() {
    let all = steps();
    let args = vec!["--only".to_string(), "db-outage".to_string()];
    let names: Vec<&str> = select(&all, &args)
        .unwrap()
        .iter()
        .map(|step| step.name)
        .collect();
    assert_eq!(names, vec!["db-outage"]);
    assert!(select(&all, &["--only".to_string(), "nope".to_string()]).is_err());
    assert!(select(&all, &["--fast".to_string()]).is_err());
}

#[test]
fn steps_are_unique_and_keep_the_declared_order() {
    let names: Vec<&str> = steps().iter().map(|step| step.name).collect();
    let mut expected = vec![
        "freeze-linux",
        "resident-orchestrator",
        "fabric-over-limit",
        "task-partition",
        "vm-suspend",
        "task-partition-vm",
        "db-outage",
    ];
    if cfg!(unix) {
        expected.extend(["slow-disk", "disk-full"]);
    }
    expected.extend([
        "mixed-cluster",
        "rooms-cluster",
        "fly-cluster",
        "notify-relay",
        "shutdown-load",
        "upgrade-mix",
    ]);
    assert_eq!(names, expected);
}
