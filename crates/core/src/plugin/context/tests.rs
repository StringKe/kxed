use super::*;
use crate::plugin::{AppState, PluginPhase, PluginStopSignal};
use std::time::Instant;

const TOTAL: Duration = Duration::from_secs(12);
const QUARTER: Duration = Duration::from_secs(3);
const FLOOR: Duration = Duration::from_millis(250);

fn stop_context(remaining: Duration, total: Duration, phase: PluginPhase) -> PluginStop {
    let (_signal, stop) = PluginStopSignal::new();
    let deadline = Instant::now() + remaining;
    PluginStop::new(
        AppState::default(),
        stop,
        deadline,
        total,
        phase,
        Vec::new().into(),
    )
}

fn drain_context(remaining: Duration) -> PluginStop {
    stop_context(remaining, TOTAL, PluginPhase::Drain)
}

#[test]
fn a_slice_is_a_fraction_of_the_total_budget() {
    let context = drain_context(TOTAL);
    assert_eq!(context.total_budget(), TOTAL);
    assert_eq!(context.slice(0.25, FLOOR), QUARTER);
    assert_eq!(context.phase(), PluginPhase::Drain);
    assert!(context.abandoned().is_empty());
}

#[test]
fn an_out_of_range_fraction_is_clamped_to_the_remaining_budget() {
    let context = drain_context(TOTAL);
    let whole = context.slice(4.0, Duration::ZERO);
    assert!(whole <= TOTAL);
    assert!(whole > Duration::from_secs(11));
    assert_eq!(context.slice(-1.0, FLOOR), FLOOR);
}

#[test]
fn a_nan_fraction_falls_back_to_the_floor() {
    let context = drain_context(TOTAL);
    assert_eq!(context.slice(f32::NAN, FLOOR), FLOOR);
}

#[test]
fn an_exhausted_budget_slices_to_zero() {
    let context = drain_context(Duration::ZERO);
    assert_eq!(context.remaining(), Duration::ZERO);
    assert_eq!(context.slice(0.5, FLOOR), Duration::ZERO);
}

#[test]
fn a_floor_larger_than_the_remaining_budget_is_truncated() {
    let context = drain_context(Duration::from_millis(100));
    let sliced = context.slice(0.0, Duration::from_secs(5));
    assert!(sliced <= Duration::from_millis(100));
    assert!(sliced > Duration::from_millis(50));
}

#[test]
fn a_large_total_budget_cannot_overflow_a_bounded_cleanup_slice() {
    let remaining = Duration::from_secs(2);
    let context = stop_context(remaining, Duration::MAX, PluginPhase::Shutdown);
    for fraction in [1.0, 4.0, f32::INFINITY] {
        let slice = context.slice(fraction, Duration::ZERO);
        assert!(slice <= remaining);
        assert!(slice > Duration::from_secs(1));
    }
}

#[test]
fn a_whole_budget_slice_preserves_representable_subsecond_precision() {
    let total = Duration::new(86_400, 1);
    let context = stop_context(Duration::from_secs(172_800), total, PluginPhase::Drain);
    assert_eq!(context.slice(1.0, Duration::ZERO), total);
}
