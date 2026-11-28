use crate::task::runtime::{RemoteAdmission, RuntimeShared};
use crate::task::{RemoteExecuteRequest, RemoteRejection};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 远端执行时限取协调者给出的上下文截止时刻与单次尝试期限中的较早者，均未设置时使用 `remote_execute_timeout`。
pub(in crate::task::service) fn remote_budget(
    request: &RemoteExecuteRequest,
    default: Duration,
) -> Duration {
    let Some(deadline) = [
        request.context_deadline_unix_ms,
        request.attempt_deadline_unix_ms,
    ]
    .into_iter()
    .flatten()
    .min()
    .and_then(system_time_from_millis) else {
        return default;
    };
    deadline
        .duration_since(SystemTime::now())
        .unwrap_or_default()
}

pub(in crate::task::service) fn system_time_from_millis(millis: u64) -> Option<SystemTime> {
    UNIX_EPOCH.checked_add(Duration::from_millis(millis))
}

impl RuntimeShared {
    /// 入站远端执行与本机提交共享就绪字节、结果字节、运行并发与队列名额；额度不足时立即返回 `Busy`，避免阻塞会话通道。
    pub(in crate::task::service) fn admit_remote_execution(
        &self,
        payload_bytes: usize,
        result_limit: usize,
        queue: Option<&str>,
    ) -> Result<RemoteAdmission, RemoteRejection> {
        // 排空启动后拒收新的入站执行以保障在途计数收敛归零，已接纳的执行正常完成。
        if !self.is_activated() {
            return Err(RemoteRejection::Closed);
        }
        if self.draining.load(std::sync::atomic::Ordering::Acquire)
            || self.stopping.load(std::sync::atomic::Ordering::Acquire)
            || self.done.load(std::sync::atomic::Ordering::Acquire)
        {
            return Err(RemoteRejection::Closed);
        }
        if !self.ready_pool.accepts(payload_bytes) || !self.result_pool.accepts(result_limit) {
            return Err(RemoteRejection::Busy);
        }
        let payload = self
            .ready_pool
            .try_acquire_raw(payload_bytes)
            .map_err(|_| RemoteRejection::Closed)?
            .ok_or(RemoteRejection::Busy)?;
        let result = self
            .result_pool
            .try_acquire_raw(result_limit)
            .map_err(|_| RemoteRejection::Closed)?
            .ok_or(RemoteRejection::Busy)?;
        let running =
            self.remote_running
                .clone()
                .try_acquire_owned()
                .map_err(|error| match error {
                    tokio::sync::TryAcquireError::Closed => RemoteRejection::Closed,
                    tokio::sync::TryAcquireError::NoPermits => RemoteRejection::Busy,
                })?;
        let queue = self
            .queue_slots
            .try_acquire(queue)
            .ok_or(RemoteRejection::Busy)?;
        Ok(RemoteAdmission {
            _payload: payload,
            _result: result,
            _running: running,
            _queue: queue,
            _in_flight: crate::task::runtime::InflightGuard::new(
                self.inflight.clone(),
                self.idle.clone(),
            ),
        })
    }
}
