use super::progress::Forwarding;
use super::TaskCtx;
use crate::task::codec::{decode_payload, encode_payload, PayloadError};
use crate::task::durable::{ExecutionLease, ProgressRefused};
use crate::task::sealed::Sealer;
use crate::task::TaskControlError;
use bytes::Bytes;
use kxed_core::AppErr;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// `TaskCtx::snooze_for` 的上限。
pub(crate) const MAX_SNOOZE: Duration = Duration::from_secs(30 * 24 * 3600);

/// 进度写到哪里：显式内存模式留在本进程，持久模式经租约写进记录，转发执行送回持有 attempt 的进程。
enum Sink {
    Memory,
    Lease(Arc<ExecutionLease>),
    Forwarded(Forwarding),
}

/// 一次 attempt 的检查点与推迟句柄，随重试带到下一次 attempt。
/// `saved` 是落库形式：`encrypted` 声明在持久模式下是密文，读回时经 `sealer` 解开。
pub(crate) struct AttemptControl {
    attempt: u32,
    limit: usize,
    sink: Sink,
    sealer: Sealer,
    saved: Mutex<Option<Bytes>>,
    snooze: Mutex<Option<Duration>>,
    handoff: AtomicBool,
}

impl AttemptControl {
    pub fn new(
        attempt: u32,
        limit: usize,
        lease: Option<Arc<ExecutionLease>>,
        sealer: Sealer,
        saved: Option<Bytes>,
    ) -> Arc<Self> {
        let sink = lease.map_or(Sink::Memory, Sink::Lease);
        Self::with_sink(attempt, limit, sink, sealer, saved)
    }

    pub fn forwarded(
        attempt: u32,
        limit: usize,
        forwarding: Forwarding,
        sealer: Sealer,
        saved: Option<Bytes>,
    ) -> Arc<Self> {
        Self::with_sink(attempt, limit, Sink::Forwarded(forwarding), sealer, saved)
    }

    fn with_sink(
        attempt: u32,
        limit: usize,
        sink: Sink,
        sealer: Sealer,
        saved: Option<Bytes>,
    ) -> Arc<Self> {
        Arc::new(Self {
            attempt,
            limit,
            sink,
            sealer,
            saved: Mutex::new(saved),
            snooze: Mutex::new(None),
            handoff: AtomicBool::new(false),
        })
    }

    pub fn saved(&self) -> Option<Bytes> {
        self.saved
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// 转发执行的持久 attempt 从租约快照读回进度，handler 开始之前写入一次。
    pub fn seed(&self, saved: Option<Bytes>) {
        *self.saved.lock().unwrap_or_else(PoisonError::into_inner) = saved;
    }

    pub fn snoozed(&self) -> Option<Duration> {
        *self.snooze.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn snooze(&self, delay: Duration) -> Result<(), TaskControlError> {
        if delay > MAX_SNOOZE {
            return Err(TaskControlError::SnoozeTooLong { limit: MAX_SNOOZE });
        }
        *self.snooze.lock().unwrap_or_else(PoisonError::into_inner) = Some(delay);
        Ok(())
    }

    pub fn request_handoff(&self) {
        self.handoff.store(true, Ordering::Release);
    }

    pub fn is_handoff_requested(&self) -> bool {
        self.handoff.load(Ordering::Acquire)
    }

    fn sealed(&self) -> bool {
        match &self.sink {
            Sink::Memory => false,
            Sink::Lease(_) => true,
            Sink::Forwarded(forwarding) => forwarding.durable,
        }
    }

    /// 写入已编码的进度：本机 handler 的检查点与转发执行送回的进度都经这里落到本 attempt。
    pub async fn store(&self, bytes: Bytes) -> Result<(), TaskControlError> {
        let limit = self.limit;
        if bytes.len() > limit {
            return Err(TaskControlError::TooLarge { limit });
        }
        match &self.sink {
            Sink::Memory => {}
            Sink::Lease(lease) => lease
                .save_progress(self.attempt, bytes.clone())
                .await
                .map_err(|refused| match refused {
                    ProgressRefused::TooLarge => TaskControlError::TooLarge { limit },
                    ProgressRefused::Lost => TaskControlError::LeaseLost,
                    ProgressRefused::Storage(error) => TaskControlError::Storage(error),
                })?,
            Sink::Forwarded(_) => return Err(TaskControlError::Unsupported),
        }
        self.seed(Some(bytes));
        Ok(())
    }
}

impl TaskCtx {
    fn control(&self) -> Result<&AttemptControl, TaskControlError> {
        self.attempt_control
            .as_deref()
            .ok_or(TaskControlError::Unsupported)
    }

    /// 持久化保存当前任务的业务检查点，后续重试或跨节点接管时可通过 [`TaskCtx::last_checkpoint`] 读回；超出 `max_input` 返回 `TooLarge`，租约失效返回 `LeaseLost`。
    pub async fn checkpoint<S: Serialize + ?Sized>(
        &self,
        state: &S,
    ) -> Result<(), TaskControlError> {
        let control = self.control()?;
        let limit = control.limit;
        let refused = |error| match error {
            PayloadError::TooLarge => TaskControlError::TooLarge { limit },
            PayloadError::Invalid => TaskControlError::Codec,
        };
        let mut bytes = encode_payload(state, limit).map_err(refused)?;
        if control.sealed() {
            bytes = (control.sealer.seal)(self.as_ref(), bytes, limit).map_err(refused)?;
        }
        let Sink::Forwarded(forwarding) = &control.sink else {
            return control.store(bytes).await;
        };
        forwarding
            .send(self.id, control.attempt, bytes.clone(), limit)
            .await?;
        control.seed(Some(bytes));
        Ok(())
    }

    /// 最近一次 [`TaskCtx::checkpoint`] 写下的进度；这条记录还没写过时为 `None`。
    pub fn last_checkpoint<S: DeserializeOwned>(&self) -> Result<Option<S>, TaskControlError> {
        let control = self.control()?;
        let Some(saved) = control.saved() else {
            return Ok(None);
        };
        (control.sealer.open)(self.as_ref(), saved)
            .and_then(|plain| decode_payload(&plain))
            .map(Some)
            .map_err(|_| TaskControlError::Codec)
    }

    /// 将当前尝试标记为延后 `delay` 执行：处理器随后返回 `Ok` 时记录退回 `Scheduled`，到期沿用当前 attempt 编号与键值约束重新领取（上限 30 天）。
    pub fn snooze_for(&self, delay: Duration) -> Result<(), TaskControlError> {
        self.control()?.snooze(delay)
    }

    /// 在当前租约下保存最后一次检查点并标记协作交还：处理器直接 `return Err(ctx.yield_for_handoff(&state).await)`，
    /// 调度器会立即释放租约并将持久记录置回 `Queued` 供其他存活实例秒级续跑，不消耗业务 `attempt` 重试次数；
    /// 已失租时直接返回 `task_lease_lost`，Map/reducer 上下文与 `checkpoint` 保持一致的拒绝语义。
    pub async fn yield_for_handoff<S: Serialize + ?Sized>(&self, checkpoint: &S) -> AppErr {
        if let Err(error) = self.checkpoint(checkpoint).await {
            return error.into();
        }
        if let Ok(control) = self.control() {
            control.request_handoff();
        }
        AppErr::new(
            kxed_core::StatusCode::SERVICE_UNAVAILABLE,
            "task yielded for handoff",
        )
        .with_code("task_handoff_draining")
    }
}
