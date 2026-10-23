use super::TaskCtx;
use crate::codec::{decode_payload, encode_payload, PayloadError};
use crate::durable::{ExecutionLease, ProgressRefused};
use crate::sealed::Sealer;
use crate::TaskControlError;
use bytes::Bytes;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// `TaskCtx::snooze_for` 的上限。
pub(crate) const MAX_SNOOZE: Duration = Duration::from_secs(30 * 24 * 3600);

/// 一次 attempt 的检查点与推迟句柄：持久模式经租约写进记录，显式内存模式留在本进程，随重试带到下一次 attempt。
/// `saved` 是落库形式：`encrypted` 声明在持久模式下是密文，读回时经 `sealer` 解开。
pub(crate) struct AttemptControl {
    attempt: u32,
    limit: usize,
    lease: Option<Arc<ExecutionLease>>,
    sealer: Sealer,
    saved: Mutex<Option<Bytes>>,
    snooze: Mutex<Option<Duration>>,
}

impl AttemptControl {
    pub fn new(
        attempt: u32,
        limit: usize,
        lease: Option<Arc<ExecutionLease>>,
        sealer: Sealer,
        saved: Option<Bytes>,
    ) -> Arc<Self> {
        Arc::new(Self {
            attempt,
            limit,
            lease,
            sealer,
            saved: Mutex::new(saved),
            snooze: Mutex::new(None),
        })
    }

    pub fn saved(&self) -> Option<Bytes> {
        self.saved
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn snoozed(&self) -> Option<Duration> {
        *self.snooze.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl TaskCtx {
    fn control(&self) -> Result<&AttemptControl, TaskControlError> {
        self.attempt_control
            .as_deref()
            .ok_or(TaskControlError::Unsupported)
    }

    /// 把这条记录做到哪里写进记录本身，重试或换进程接管后用 [`TaskCtx::last_checkpoint`] 读回。
    /// 编码后不得超过声明的 `max_input`；持久模式在租约下写入，租约已丢时返回 `LeaseLost`，记录不变。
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
        if let Some(lease) = &control.lease {
            bytes = (control.sealer.seal)(self.as_ref(), bytes, limit).map_err(refused)?;
            lease
                .save_progress(control.attempt, bytes.clone())
                .await
                .map_err(|refused| match refused {
                    ProgressRefused::TooLarge => TaskControlError::TooLarge { limit },
                    ProgressRefused::Lost => TaskControlError::LeaseLost,
                    ProgressRefused::Storage(error) => TaskControlError::Storage(error),
                })?;
        }
        *control.saved.lock().unwrap_or_else(PoisonError::into_inner) = Some(bytes);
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

    /// 标记这次执行推迟 `delay`：handler 随后返回 `Ok` 时不结算，记录回到 `Scheduled`，`delay` 后由任一进程以同一 attempt 再领取，
    /// 不计重试，唯一键与互斥键照旧；返回 `Err` 时按失败处理，标记作废。超过 30 天返回 `SnoozeTooLong`，多次调用取最后一次。
    pub fn snooze_for(&self, delay: Duration) -> Result<(), TaskControlError> {
        let control = self.control()?;
        if delay > MAX_SNOOZE {
            return Err(TaskControlError::SnoozeTooLong { limit: MAX_SNOOZE });
        }
        *control
            .snooze
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(delay);
        Ok(())
    }
}
