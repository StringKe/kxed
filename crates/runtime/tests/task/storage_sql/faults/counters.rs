use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) fn take(left: &AtomicUsize) -> bool {
    left.fetch_update(Ordering::AcqRel, Ordering::Acquire, |left| {
        left.checked_sub(1)
    })
    .is_ok()
}

/// 被丢弃的领取 future 也要退出计数，测试据此观察后台领取是否仍存活。
pub(super) struct ClaimInFlight<'a>(pub(super) &'a AtomicUsize);

impl Drop for ClaimInFlight<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
