pub mod scripted;

use bytes::Bytes;
use kxed_task::{
    CronAnnounceFuture, CronHandoffError, CronHandoffFuture, CronOwnership, CronPlacement,
    CronRound, CronRoundFuture, CronSchedule, InstalledTaskAdapter, TaskService, TaskSettings,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// 把宣告、探测、交接与取消直接转发给同一测试进程里的另一个 `TaskService`：
/// 编解码、声明校验、代次比较与容量判定全部走真实公开 API，只把 Fabric 的
/// 跨进程路由换成一次直接调用。`reachable` 模拟对端连不上的那一轮。
pub struct PeerPlacement {
    peer: OnceLock<Arc<TaskService>>,
    ownership: Mutex<CronOwnership>,
    reachable: AtomicBool,
    announced: Mutex<Vec<Bytes>>,
    cancelled: Mutex<Vec<Bytes>>,
    probed: AtomicUsize,
}

impl PeerPlacement {
    pub fn new(peer: Arc<TaskService>, ownership: CronOwnership) -> Arc<Self> {
        let placement = Self::detached(ownership);
        placement.attach(peer);
        placement
    }

    /// 先没有对端：用来构造「本机注册时无人接纳，之后才出现对端」的场景。
    pub fn detached(ownership: CronOwnership) -> Arc<Self> {
        Arc::new(Self {
            peer: OnceLock::new(),
            ownership: Mutex::new(ownership),
            reachable: AtomicBool::new(true),
            announced: Mutex::new(Vec::new()),
            cancelled: Mutex::new(Vec::new()),
            probed: AtomicUsize::new(0),
        })
    }

    pub fn attach(&self, peer: Arc<TaskService>) {
        self.peer
            .set(peer)
            .unwrap_or_else(|_| panic!("peer already attached"));
    }

    pub fn set_ownership(&self, ownership: CronOwnership) {
        *self.ownership.lock().unwrap() = ownership;
    }

    pub fn set_reachable(&self, reachable: bool) {
        self.reachable.store(reachable, Ordering::Release);
    }

    pub fn last_announced(&self) -> Bytes {
        self.announced
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("schedule_cron must announce the template at least once")
    }

    pub fn announce_count(&self) -> usize {
        self.announced.lock().unwrap().len()
    }

    pub fn cancel_count(&self) -> usize {
        self.cancelled.lock().unwrap().len()
    }

    pub fn probe_count(&self) -> usize {
        self.probed.load(Ordering::Acquire)
    }

    pub fn last_cancel(&self) -> Bytes {
        self.cancelled
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("cancel must fan out at least once")
    }

    fn target(&self) -> Option<Arc<TaskService>> {
        self.reachable
            .load(Ordering::Acquire)
            .then(|| self.peer.get().cloned())
            .flatten()
    }
}

impl CronPlacement for PeerPlacement {
    fn ownership(&self, _schedule: &[u8; 16]) -> CronOwnership {
        *self.ownership.lock().unwrap()
    }

    fn send_seen_handoff(
        &self,
        _schedule: &[u8; 16],
        payload: Bytes,
        _deadline: Duration,
    ) -> CronHandoffFuture {
        let target = self.target();
        Box::pin(async move {
            let Some(peer) = target else {
                return Err(CronHandoffError::Unreachable);
            };
            peer.accept_seen_handoff(payload)
                .await
                .map_err(|_| CronHandoffError::Unreachable)
        })
    }

    fn announce_schedule(&self, payload: Bytes, _deadline: Duration) -> CronAnnounceFuture {
        self.announced.lock().unwrap().push(payload.clone());
        let target = self.target();
        Box::pin(async move {
            match target {
                Some(peer) => peer
                    .accept_cron_admit(payload)
                    .await
                    .ok()
                    .into_iter()
                    .collect(),
                None => Vec::new(),
            }
        })
    }

    fn announce_schedule_to_owner(
        &self,
        _schedule: &[u8; 16],
        payload: Bytes,
        deadline: Duration,
    ) -> CronAnnounceFuture {
        self.announce_schedule(payload, deadline)
    }

    fn cancel_schedule(&self, payload: Bytes, _deadline: Duration) -> CronRoundFuture {
        self.cancelled.lock().unwrap().push(payload.clone());
        let target = self.target();
        let attached = self.peer.get().is_some();
        Box::pin(async move { forward(target, attached, payload, true).await })
    }

    fn probe_schedule(&self, payload: Bytes, _deadline: Duration) -> CronRoundFuture {
        self.probed.fetch_add(1, Ordering::Release);
        let target = self.target();
        let attached = self.peer.get().is_some();
        Box::pin(async move { forward(target, attached, payload, false).await })
    }
}

/// 没挂对端等于本机就是唯一成员，是确定结论；挂了对端却连不上是失联，必须
/// 报 `unreachable`，否则调用方会把「问不到人」当成「没人反对」。
async fn forward(
    target: Option<Arc<TaskService>>,
    attached: bool,
    payload: Bytes,
    cancel: bool,
) -> CronRound {
    let Some(peer) = target else {
        return if attached {
            unreachable_round()
        } else {
            CronRound::empty()
        };
    };
    let reply = if cancel {
        peer.accept_cron_cancel(payload).await
    } else {
        peer.accept_cron_admit(payload).await
    };
    match reply {
        Ok(reply) => CronRound {
            replies: vec![reply],
            unreachable: 0,
        },
        Err(_) => unreachable_round(),
    }
}

fn unreachable_round() -> CronRound {
    CronRound {
        replies: Vec::new(),
        unreachable: 1,
    }
}

/// 固定归属的 placement：没有对端，只用来控制某个进程触发还是不触发。
pub struct FixedPlacement(Mutex<CronOwnership>);

impl FixedPlacement {
    pub fn new(ownership: CronOwnership) -> Arc<Self> {
        Arc::new(Self(Mutex::new(ownership)))
    }

    pub fn set(&self, ownership: CronOwnership) {
        *self.0.lock().unwrap() = ownership;
    }
}

impl CronPlacement for FixedPlacement {
    fn ownership(&self, _schedule: &[u8; 16]) -> CronOwnership {
        *self.0.lock().unwrap()
    }

    fn send_seen_handoff(
        &self,
        _schedule: &[u8; 16],
        _payload: Bytes,
        _deadline: Duration,
    ) -> CronHandoffFuture {
        Box::pin(async { Err(CronHandoffError::Unreachable) })
    }
}

pub fn service_with(settings: TaskSettings, placement: Arc<dyn CronPlacement>) -> TaskService {
    TaskService::with_adapter_and_placement(
        settings,
        InstalledTaskAdapter::local().inner(),
        placement,
    )
    .unwrap()
}

pub fn every_second() -> CronSchedule {
    CronSchedule::parse("* * * * * * *").unwrap()
}

/// 需要把虚拟时钟推过一个重宣告周期的用例用它：每秒触发会在这 30 秒里堆出
/// 三十个 instant 的补进，把断言淹没在 catch-up 里。
pub fn every_minute() -> CronSchedule {
    CronSchedule::parse("0 * * * * * *").unwrap()
}

pub fn metric_value(metrics: &str, needle: &str) -> u64 {
    metrics
        .lines()
        .find_map(|line| line.strip_prefix(needle))
        .unwrap_or_else(|| panic!("missing `{needle}` line in metrics output:\n{metrics}"))
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("non-numeric value for `{needle}` in metrics output"))
}

pub fn cancel_total(metrics: &str, outcome: &str) -> u64 {
    metric_value(
        metrics,
        &format!("kxed_task_cron_cancel_total{{outcome=\"{outcome}\"}} "),
    )
}

pub fn fence_total(metrics: &str, outcome: &str) -> u64 {
    metric_value(
        metrics,
        &format!("kxed_task_cron_fence_total{{outcome=\"{outcome}\"}} "),
    )
}

pub fn tombstone_evicted(metrics: &str, state: &str) -> u64 {
    metric_value(
        metrics,
        &format!("kxed_task_cron_tombstone_evicted_total{{state=\"{state}\"}} "),
    )
}

pub fn seen_transfer_total(metrics: &str, outcome: &str) -> u64 {
    metric_value(
        metrics,
        &format!("kxed_task_cron_seen_transfer_total{{outcome=\"{outcome}\"}} "),
    )
}

pub fn accepted_total(metrics: &str) -> u64 {
    metric_value(
        metrics,
        "kxed_task_cron_occurrence_total{outcome=\"accepted\"} ",
    )
}
