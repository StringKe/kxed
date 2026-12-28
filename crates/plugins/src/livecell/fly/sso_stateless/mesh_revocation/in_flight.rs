//! single-flight 发起方的清理守卫。

use super::{CacheKey, CacheState, RevocationVerdict};
use std::sync::RwLock;
use tokio::sync::watch;

/// 发起方持有。发起请求被取消（客户端断开）时 drop 同样摘掉 in_flight 条目并关闭通道，
/// 等待方看到通道关闭就重新发起校验；否则残留条目会让同一票据此后的校验空转，拿不到结论。
pub(super) struct InFlightGuard<'a> {
    state: &'a RwLock<CacheState>,
    key: CacheKey,
    tx: watch::Sender<Option<RevocationVerdict>>,
}

impl<'a> InFlightGuard<'a> {
    pub(super) fn new(
        state: &'a RwLock<CacheState>,
        key: CacheKey,
        tx: watch::Sender<Option<RevocationVerdict>>,
    ) -> Self {
        Self { state, key, tx }
    }

    /// 先把结论发给等待方，再由 drop 摘掉条目。
    pub(super) fn finish(self, verdict: RevocationVerdict) {
        self.tx.send_replace(Some(verdict));
    }
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        let Ok(mut state) = self.state.write() else {
            return;
        };
        // 条目可能已被后来的发起方替换，只摘自己这一路的。
        if state
            .in_flight
            .get(&self.key)
            .is_some_and(|rx| rx.same_channel(&self.tx.subscribe()))
        {
            state.in_flight.remove(&self.key);
        }
    }
}
