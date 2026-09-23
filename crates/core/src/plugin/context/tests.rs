use super::*;
use crate::plugin::PluginStopSignal;

const TOTAL: Duration = Duration::from_secs(12);
const QUARTER: Duration = Duration::from_secs(3);
const FLOOR: Duration = Duration::from_millis(250);

fn drain_context(remaining: Duration) -> PluginDrain {
    let (_signal, stop) = PluginStopSignal::new();
    let deadline = Instant::now() + remaining;
    PluginDrain::new(AppState::default(), stop, deadline, TOTAL)
}

fn shutdown_context(remaining: Duration) -> PluginShutdown {
    let (_signal, stop) = PluginStopSignal::new();
    let deadline = Instant::now() + remaining;
    PluginShutdown::new(AppState::default(), stop, deadline, TOTAL)
}

#[test]
fn a_slice_is_a_fraction_of_the_total_budget() {
    let context = drain_context(TOTAL);
    assert_eq!(context.total_budget(), TOTAL);
    assert_eq!(context.slice(0.25, FLOOR), QUARTER);
    assert_eq!(shutdown_context(TOTAL).total_budget(), TOTAL);
    assert_eq!(shutdown_context(TOTAL).slice(0.25, FLOOR), QUARTER);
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
    let shutdown = shutdown_context(Duration::ZERO);
    assert_eq!(shutdown.slice(0.5, FLOOR), Duration::ZERO);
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
    let (_signal, stop) = PluginStopSignal::new();
    let remaining = Duration::from_secs(2);
    let deadline = Instant::now() + remaining;
    let drain = PluginDrain::new(AppState::default(), stop.clone(), deadline, Duration::MAX);
    let shutdown = PluginShutdown::new(AppState::default(), stop, deadline, Duration::MAX);
    for fraction in [1.0, 4.0, f32::INFINITY] {
        for slice in [
            drain.slice(fraction, Duration::ZERO),
            shutdown.slice(fraction, Duration::ZERO),
        ] {
            assert!(slice <= remaining);
            assert!(slice > Duration::from_secs(1));
        }
    }
}

#[test]
fn a_whole_budget_slice_preserves_representable_subsecond_precision() {
    let (_signal, stop) = PluginStopSignal::new();
    let total = Duration::new(86_400, 1);
    let deadline = Instant::now() + Duration::from_secs(172_800);
    let context = PluginDrain::new(AppState::default(), stop, deadline, total);
    assert_eq!(context.slice(1.0, Duration::ZERO), total);
}
