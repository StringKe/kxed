use super::{Evidence, Summary, check};
use crate::datasource::events::{Event, Kind};
use crate::datasource::handler::Settled;
use crate::datasource::ledger::Row;

const ISOLATED: u32 = 3;
const TAKER: u32 = 1;

fn event(task: &str, attempt: u32, kind: Kind, at_micros: u64) -> Event {
    Event {
        task: task.into(),
        attempt,
        kind,
        at_micros,
    }
}

fn settled(task: &str, pid: u32, attempt: u32) -> Settled {
    Settled {
        task: task.into(),
        sequence: 0,
        pid,
        attempt,
    }
}

fn row(task: &str, pid: u32, attempt: u32, written_at_micros: u64) -> Row {
    Row {
        task: task.into(),
        pid,
        attempt,
        written_at_micros,
    }
}

struct Case {
    ids: Vec<String>,
    events: Vec<(u32, Vec<Event>)>,
    outcomes: Vec<Settled>,
    rows: Vec<Row>,
}

impl Case {
    fn handover(takeover_at: u64) -> Self {
        Self {
            ids: vec!["a".into(), "b".into()],
            events: vec![
                (
                    ISOLATED,
                    vec![
                        event("a", 1, Kind::Started, 100),
                        event("a", 1, Kind::Revoked, 3_100),
                    ],
                ),
                (
                    TAKER,
                    vec![
                        event("b", 1, Kind::Started, 50),
                        event("b", 1, Kind::Returned, 6_050),
                        event("a", 2, Kind::Started, takeover_at),
                    ],
                ),
            ],
            outcomes: vec![settled("a", TAKER, 2), settled("b", TAKER, 1)],
            rows: vec![row("a", TAKER, 2, 9_200), row("b", TAKER, 1, 6_000)],
        }
    }

    fn check(&self) -> Result<Summary, String> {
        check(&Evidence {
            isolated_pid: ISOLATED,
            cut_requested_micros: 500,
            cut_applied_micros: 600,
            healed_micros: 20_000,
            ids: &self.ids,
            events: &self.events,
            outcomes: &self.outcomes,
            rows: &self.rows,
        })
    }
}

#[test]
fn handover_after_revocation_with_one_side_effect_passes() {
    let summary = Case::handover(3_200).check().unwrap();
    assert_eq!(
        summary,
        Summary {
            stranded: 1,
            min_handover_gap_micros: 100,
            max_revoke_after_cut_micros: 2_500,
        }
    );
}

#[test]
fn takeover_before_revocation_fails() {
    let error = Case::handover(3_000).check().unwrap_err();
    assert!(
        error.contains("before the isolated handler was revoked"),
        "{error}"
    );
}

#[test]
fn duplicate_or_mismatched_side_effects_fail() {
    let mut duplicated = Case::handover(3_200);
    duplicated.rows.push(row("a", ISOLATED, 1, 20_500));
    let error = duplicated.check().unwrap_err();
    assert!(error.contains("2 committed side effects"), "{error}");
    let mut mismatched = Case::handover(3_200);
    mismatched.rows[0] = row("a", ISOLATED, 1, 2_000);
    let error = mismatched.check().unwrap_err();
    assert!(error.contains("result settled by pid 1"), "{error}");
    let mut missing = Case::handover(3_200);
    missing.rows.pop();
    assert!(missing.check().unwrap_err().contains("1 of 2 Tasks"));
    let mut early = Case::handover(3_200);
    early.rows[0].written_at_micros = 3_000;
    assert!(
        early
            .check()
            .unwrap_err()
            .contains("predates the revocation")
    );
}

#[test]
fn outcome_without_a_matching_handler_start_fails() {
    let mut phantom = Case::handover(3_200);
    phantom.outcomes[1].attempt = 2;
    phantom.rows[1].attempt = 2;
    let error = phantom.check().unwrap_err();
    assert!(
        error.contains("without a matching handler start"),
        "{error}"
    );
}

#[test]
fn isolated_handler_that_keeps_running_fails() {
    let mut unrevoked = Case::handover(3_200);
    unrevoked.events[0].1.pop();
    assert!(unrevoked.check().unwrap_err().contains("never revoked"));
    let mut effect = Case::handover(3_200);
    effect.events[0]
        .1
        .insert(1, event("a", 1, Kind::SideEffect, 2_000));
    assert!(
        effect
            .check()
            .unwrap_err()
            .contains("after losing the datasource")
    );
    let mut late = Case::handover(3_200);
    late.events[0].1.push(event("a", 1, Kind::Revoked, 25_000));
    assert!(
        late.check()
            .unwrap_err()
            .contains("after the datasource healed")
    );
}

#[test]
fn scenario_without_a_stranded_handler_fails() {
    let mut idle = Case::handover(3_200);
    idle.events[0].1.clear();
    let error = idle.check().unwrap_err();
    assert!(error.contains("held no running ledger Task"), "{error}");
}
