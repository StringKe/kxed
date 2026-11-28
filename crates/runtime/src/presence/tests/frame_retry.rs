use super::*;
use crate::presence::runtime::FrameRetry;
use std::collections::HashSet;

#[test]
fn busy_frame_retry_doubles_from_two_milliseconds_with_half_jitter() {
    let unbounded = Duration::from_secs(3600);
    for peer in 0..16 {
        let mut retry = FrameRetry::new(NodeId(peer));
        for attempt in 0..12 {
            let base = Duration::from_millis(2) * (1 << attempt);
            let waited = retry.next_delay(unbounded);
            assert!(waited >= base / 2, "{peer}/{attempt}: {waited:?}");
            assert!(waited <= base, "{peer}/{attempt}: {waited:?}");
        }
    }
}

#[test]
fn busy_frame_retry_never_waits_past_the_remaining_deadline() {
    let mut retry = FrameRetry::new(NodeId(1));
    for _ in 0..8 {
        retry.next_delay(Duration::from_secs(3600));
    }
    let remaining = Duration::from_millis(3);
    assert_eq!(retry.next_delay(remaining), remaining);
    assert_eq!(retry.next_delay(Duration::ZERO), Duration::ZERO);
}

#[test]
fn peers_rejected_together_do_not_retry_in_lockstep() {
    let unbounded = Duration::from_secs(3600);
    let schedules: HashSet<Vec<Duration>> = (0..32)
        .map(|peer| {
            let mut retry = FrameRetry::new(NodeId(peer));
            (0..6).map(|_| retry.next_delay(unbounded)).collect()
        })
        .collect();
    assert!(
        schedules.len() > 1,
        "every peer retried on the same schedule"
    );
}
