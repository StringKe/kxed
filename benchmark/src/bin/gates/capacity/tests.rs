use super::report::median;
use super::*;

fn measurement(processes: usize, tell: u64, ask: u64, cpu: u64) -> Measurement {
    Measurement {
        processes,
        trials: TRIALS,
        tell,
        ask,
        cpu,
        http: tell,
        min_worker_tell: 1,
        min_worker_ask: 1,
        min_worker_cpu: 1,
        min_worker_http: 1,
    }
}

#[test]
fn median_selects_middle_trial() {
    assert_eq!(median([90, 400, 100]), 100);
}

#[test]
fn contract_keeps_n2_hard_floor_and_high_tier_tolerance() {
    let passing = [
        measurement(1, 100, 10, 100),
        measurement(2, 100, 8, 101),
        measurement(4, 90, 7, 90),
        measurement(8, 95, 5, 110),
        measurement(10, 120, 4, 99),
    ];
    assert!(failures(&passing).is_empty());

    let mut failing = passing;
    failing[1].http = 99;
    failing[1].tell = 99;
    failing[4].cpu = 89;
    let found = failures(&failing);
    assert!(found.iter().any(|failure| failure.contains("N2 HTTP")));
    assert!(found.iter().any(|failure| failure.contains("N2 tell")));
    assert!(found.iter().any(|failure| failure.contains("N10 cpu")));
}

#[test]
fn ask_ratio_is_info_but_each_worker_must_complete() {
    let mut measurements = [
        measurement(1, 100, 100, 100),
        measurement(2, 200, 1, 200),
        measurement(4, 300, 1, 300),
        measurement(8, 400, 1, 400),
        measurement(10, 500, 1, 500),
    ];
    assert!(failures(&measurements).is_empty());
    measurements[4].min_worker_ask = 0;
    assert!(
        failures(&measurements)
            .iter()
            .any(|failure| failure.contains("zero completed local asks"))
    );
}
