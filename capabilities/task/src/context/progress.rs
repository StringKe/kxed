use super::TaskCtx;
use crate::codec::{decode_payload, encode_payload, PayloadError};
use crate::durable::{ExecutionLease, ProgressRefused};
use crate::TaskControlError;
use bytes::Bytes;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::sync::{Arc, Mutex, PoisonError};

/// 一次 attempt 的检查点句柄：持久模式经租约写进记录，显式内存模式留在本进程，随重试带到下一次 attempt。
pub(crate) struct Progress {
    attempt: u32,
    limit: usize,
    lease: Option<Arc<ExecutionLease>>,
    saved: Mutex<Option<Bytes>>,
}

impl Progress {
    pub fn new(
        attempt: u32,
        limit: usize,
        lease: Option<Arc<ExecutionLease>>,
        saved: Option<Bytes>,
    ) -> Arc<Self> {
        Arc::new(Self {
            attempt,
            limit,
            lease,
            saved: Mutex::new(saved),
        })
    }

    pub fn saved(&self) -> Option<Bytes> {
        self.saved
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl TaskCtx {
    fn attempt_progress(&self) -> Result<&Progress, TaskControlError> {
        self.progress
            .as_deref()
            .ok_or(TaskControlError::Unsupported)
    }

    /// 把这条记录做到哪里写进记录本身，重试或换进程接管后用 [`TaskCtx::last_checkpoint`] 读回。
    /// 编码后不得超过声明的 `max_input`；持久模式在租约下写入，租约已丢时返回 `LeaseLost`，记录不变。
    pub async fn checkpoint<S: Serialize + ?Sized>(
        &self,
        state: &S,
    ) -> Result<(), TaskControlError> {
        let progress = self.attempt_progress()?;
        let limit = progress.limit;
        let bytes = encode_payload(state, limit).map_err(|error| match error {
            PayloadError::TooLarge => TaskControlError::TooLarge { limit },
            PayloadError::Invalid => TaskControlError::Codec,
        })?;
        if let Some(lease) = &progress.lease {
            lease
                .save_progress(progress.attempt, bytes.clone())
                .await
                .map_err(|refused| match refused {
                    ProgressRefused::TooLarge => TaskControlError::TooLarge { limit },
                    ProgressRefused::Lost => TaskControlError::LeaseLost,
                    ProgressRefused::Storage(error) => TaskControlError::Storage(error),
                })?;
        }
        *progress
            .saved
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(bytes);
        Ok(())
    }

    /// 最近一次 [`TaskCtx::checkpoint`] 写下的进度；这条记录还没写过时为 `None`。
    pub fn last_checkpoint<S: DeserializeOwned>(&self) -> Result<Option<S>, TaskControlError> {
        self.attempt_progress()?
            .saved()
            .map(|bytes| decode_payload(&bytes).map_err(|_| TaskControlError::Codec))
            .transpose()
    }
}
