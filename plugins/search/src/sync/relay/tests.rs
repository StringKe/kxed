use super::RelayReport;

#[test]
fn a_round_that_only_abandoned_keys_is_stalled() {
    let abandoned = RelayReport {
        abandoned: 1,
        ..RelayReport::default()
    };
    assert!(abandoned.stalled());
    assert!(!RelayReport {
        written: 1,
        ..abandoned
    }
    .stalled());
}
