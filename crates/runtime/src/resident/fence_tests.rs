//! 属性测试：覆盖 `FenceSource` 边界进位、`u64::MAX` 拒收与严格单调性不变量（对应 fix 6ce58768f）。

use super::fence::{FenceSource, MAX_FENCE_LEAD_SECS, SECOND_SHIFT};
use proptest::prelude::*;

fn fence_near_boundary(now: u64) -> impl Strategy<Value = u64> {
    let max_sec = now.saturating_add(MAX_FENCE_LEAD_SECS).min(u32::MAX as u64);
    let boundary = (max_sec << SECOND_SHIFT) | 0xFFFF_FFFF;
    prop_oneof![
        Just(u64::MAX),
        Just(u64::MAX - 1),
        Just(boundary),
        Just(boundary.saturating_sub(1)),
        Just(boundary.saturating_add(1)),
        any::<u64>(),
    ]
}

proptest! {
    #[test]
    fn proptest_fence_observe_boundary_and_u64_max(
        now in 0u64..=(u32::MAX as u64),
        fence in any::<u64>(),
    ) {
        let source = FenceSource::new();
        prop_assert!(!source.observe_at(u64::MAX, now));

        let accepted = source.observe_at(fence, now);
        let expected_accept = fence
            .checked_add(1)
            .is_some_and(|next| (next >> SECOND_SHIFT).saturating_sub(now) <= MAX_FENCE_LEAD_SECS);
        prop_assert_eq!(accepted, expected_accept);

        if accepted {
            let issued = source.next_at(now).unwrap();
            prop_assert!(issued > fence, "issued={} must exceed accepted fence={}", issued, fence);
            prop_assert!(
                (issued >> SECOND_SHIFT).saturating_sub(now) <= MAX_FENCE_LEAD_SECS,
                "issued={} at now={} must never self-trigger runaway",
                issued,
                now
            );
        }
    }

    #[test]
    fn proptest_fence_boundary_carry_and_strict_monotonicity(
        now in 1_000_000u64..=(u32::MAX as u64 - MAX_FENCE_LEAD_SECS - 10),
        ops in prop::collection::vec((any::<bool>(), 0u8..6, any::<u64>()), 1..40),
    ) {
        let source = FenceSource::new();
        let boundary = ((now + MAX_FENCE_LEAD_SECS) << SECOND_SHIFT) | 0xFFFF_FFFF;
        prop_assert!(!source.observe_at(boundary, now));

        let mut last_issued: Option<u64> = None;
        for (is_observe, kind, raw) in ops {
            if is_observe {
                let candidate = match kind {
                    0 => u64::MAX,
                    1 => boundary,
                    2 => boundary - 1,
                    3 => boundary + 1,
                    4 => (now << SECOND_SHIFT) | (raw & 0xFFFF_FFFF),
                    _ => raw,
                };
                let _ = source.observe_at(candidate, now);
            } else {
                let clock = now.saturating_sub(raw % 10);
                let issued = source.next_at(clock).unwrap();
                if let Some(prev) = last_issued {
                    prop_assert!(issued > prev, "fence must be strictly increasing: {} <= {}", issued, prev);
                }
                last_issued = Some(issued);
            }
        }
    }

    #[test]
    fn proptest_fence_near_boundary_never_saturates(
        (now, fence) in (0u64..=(u32::MAX as u64)).prop_flat_map(|n| (Just(n), fence_near_boundary(n))),
    ) {
        let source = FenceSource::new();
        let accepted = source.observe_at(fence, now);
        if accepted {
            prop_assert!(fence < u64::MAX);
            let first = source.next_at(now).unwrap();
            prop_assert!(first > fence);
            prop_assert_eq!(source.next_at(now), first.checked_add(1));
        }
    }
}

#[test]
fn the_last_fence_is_issued_once_and_never_wraps_or_repeats() {
    let now = u64::from(u32::MAX);
    for remaining in 1..=32 {
        let source = FenceSource::new();
        assert!(source.observe_at(u64::MAX - remaining, now));
        for offset in (0..remaining).rev() {
            assert_eq!(source.next_at(now), Some(u64::MAX - offset));
        }
        for clock in [now, now - 1, now + 1] {
            assert_eq!(source.next_at(clock), None);
        }
    }
}

#[test]
fn a_wall_clock_outside_the_encoded_seconds_cannot_wrap_the_epoch() {
    let source = FenceSource::new();
    let now = u64::from(u32::MAX);
    assert!(!source.observe_at(1, now + 1));
    assert_eq!(source.next_at(now + 1), None);
    assert_eq!(source.next_at(now), Some(now << SECOND_SHIFT));
}
