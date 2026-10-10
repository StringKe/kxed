use super::report::{gate_check, gate_run, rate_failure, GateRun};

const SLOW: &str = "B1 1e5 tell/s\nFAIL_RATE delayed Task admit 640/s < 1000\n";
const BROKEN: &str =
    "FAIL_CONTRACT framework measurement failed: cancelled delayed Task executed\n";

#[test]
fn the_host_run_fails_rate_floors_missed_by_the_majority() {
    let run = gate_run(false, SLOW);
    assert_eq!(gate_check(1, &run, true).verdict, "FAIL");
    assert!(rate_failure(2, 3, true).is_some());
    assert!(rate_failure(1, 3, true).is_none());
}

#[test]
fn the_one_vcpu_run_records_rate_floors_as_info_and_still_fails_contracts() {
    let run = gate_run(false, SLOW);
    assert!(matches!(run, GateRun::RateOnly(_)));
    let check = gate_check(1, &run, false);
    assert_eq!(check.verdict, "INFO");
    assert!(
        check.line().starts_with("INFO kxed-gates run 1 "),
        "{check:?}"
    );
    assert!(rate_failure(3, 3, false).is_none());

    let contract = gate_check(2, &gate_run(false, BROKEN), false);
    assert_eq!(contract.verdict, "FAIL");
    assert!(
        contract.measured.starts_with("FAIL_CONTRACT "),
        "{contract:?}"
    );
}
