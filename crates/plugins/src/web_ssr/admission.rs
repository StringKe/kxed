//! 渲染名额：满额时在本次渲染预算内排队，排队人数有上限，超出上限才立即 503。

use kxed_core::AppErr;
use kxed_core::http::StatusCode;
use std::sync::Arc;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

/// 未显式配置 `max_queued` 时，排队人数上限是并发名额的这个倍数。
pub(crate) const DEFAULT_QUEUE_PER_SLOT: usize = 4;

pub(crate) struct RenderAdmission {
    permits: Arc<Semaphore>,
    queue: Arc<Semaphore>,
}

impl RenderAdmission {
    pub(crate) fn new(max_concurrency: usize, max_queued: usize) -> Self {
        Self {
            permits: Arc::new(Semaphore::new(max_concurrency)),
            queue: Arc::new(Semaphore::new(max_queued)),
        }
    }

    /// 排队时间计入渲染预算：排到名额时已用掉的那部分预算不会还给渲染，到期仍未排到回 504。
    pub(crate) async fn admit(&self, deadline: Instant) -> Result<OwnedSemaphorePermit, AppErr> {
        if let Ok(permit) = self.permits.clone().try_acquire_owned() {
            return Ok(permit);
        }
        let Ok(_queued) = self.queue.clone().try_acquire_owned() else {
            return Err(busy());
        };
        match tokio::time::timeout_at(deadline, self.permits.clone().acquire_owned()).await {
            Ok(Ok(permit)) => Ok(permit),
            Ok(Err(_closed)) => Err(busy()),
            Err(_elapsed) => Err(timed_out()),
        }
    }
}

pub(crate) fn busy() -> AppErr {
    AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "web_ssr renderer busy")
}

pub(crate) fn timed_out() -> AppErr {
    AppErr::new(StatusCode::GATEWAY_TIMEOUT, "web_ssr render timed out")
}
