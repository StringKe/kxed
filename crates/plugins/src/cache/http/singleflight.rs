use crate::cache::http::store::CachedResponse;
use crate::cache::lock::lock_ignoring_poison;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

pub(crate) enum FlightResult {
    Cached(Arc<CachedResponse>),
    Failed,
}

pub(crate) struct InFlight {
    notify: Notify,
    result: Mutex<Option<FlightResult>>,
}

#[derive(Default)]
pub(crate) struct Singleflight {
    flights: Mutex<HashMap<String, Arc<InFlight>>>,
}

pub(crate) enum FlightRole {
    Leader(FlightGuard),
    Follower(Arc<InFlight>),
}

impl Singleflight {
    pub(crate) fn acquire(self: &Arc<Self>, key: &str) -> FlightRole {
        let mut map = lock_ignoring_poison(&self.flights);
        if let Some(existing) = map.get(key) {
            return FlightRole::Follower(Arc::clone(existing));
        }
        let inflight = Arc::new(InFlight {
            notify: Notify::new(),
            result: Mutex::new(None),
        });
        map.insert(key.to_owned(), Arc::clone(&inflight));
        FlightRole::Leader(FlightGuard {
            table: Arc::clone(self),
            key: key.to_owned(),
            inflight,
            settled: false,
        })
    }
}

/// 保证单飞 Leader 在取消或 panic 时也会清理槽位并唤醒等待者，杜绝永久挂起。
pub(crate) struct FlightGuard {
    table: Arc<Singleflight>,
    key: String,
    inflight: Arc<InFlight>,
    settled: bool,
}

impl FlightGuard {
    pub(crate) fn finish(mut self, result: FlightResult) {
        self.settle(result);
        self.settled = true;
    }

    fn settle(&self, result: FlightResult) {
        {
            let mut slot = lock_ignoring_poison(&self.inflight.result);
            *slot = Some(result);
        }
        lock_ignoring_poison(&self.table.flights).remove(&self.key);
        self.inflight.notify.notify_waiters();
    }
}

impl Drop for FlightGuard {
    fn drop(&mut self) {
        if !self.settled {
            self.settle(FlightResult::Failed);
        }
    }
}

pub(crate) async fn wait_for_leader(inflight: &InFlight) -> Option<Arc<CachedResponse>> {
    // 必须先注册 notified 再检查结果槽，否则可能在读到 None 后错过唤醒通知。
    let notified = inflight.notify.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    if let Some(result) = read_flight_result(inflight) {
        return result;
    }
    notified.await;
    read_flight_result(inflight).flatten()
}

fn read_flight_result(inflight: &InFlight) -> Option<Option<Arc<CachedResponse>>> {
    let slot = lock_ignoring_poison(&inflight.result);
    slot.as_ref().map(|result| match result {
        FlightResult::Cached(entry) => Some(Arc::clone(entry)),
        FlightResult::Failed => None,
    })
}
