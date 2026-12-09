use super::super::log_tell_reject;
use kxed_utils::log_gate::LogWindow;
use crate::protocol::support::EventCount;
use kxed_runtime::fabric::Reject;
use std::sync::atomic::Ordering;
use std::time::Duration;

#[test]
fn a_burst_of_rejected_tells_logs_once_per_window() {
    let (subscriber, warnings) = EventCount::at(tracing::Level::WARN);
    let _subscriber = tracing::subscriber::set_default(subscriber);
    kxed_core::testing::pin_callsite_interest();
    let window = LogWindow::new(Duration::from_secs(3600));
    for _ in 0..500 {
        log_tell_reject(&window, 1, Reject::Busy);
    }
    assert_eq!(warnings.load(Ordering::SeqCst), 1);
}
