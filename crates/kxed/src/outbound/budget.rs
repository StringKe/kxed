//! 出站帧占用的连接与进程字节预算。进程预算的许可释放时唤醒一个等预算的发送方，等待者不按固定间隔轮询。

use kxed_presence::{ClientFrame, FrameRetentionLease, FrameSendError};
use std::any::Any;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, TryAcquireError};

/// 一次释放只唤醒一个等待者，它要的字节可能仍放不下、别的等待者却放得下，所以另按这个间隔复查。
const PROCESS_BUDGET_RECHECK: Duration = Duration::from_millis(100);

/// 一个进程只有一份出站预算；同进程里的多个测试 runtime 共用它只会多出空唤醒，复查间隔兜住被别人取走的唤醒。
static PROCESS_BUDGET_RELEASED: Notify = Notify::const_new();

/// 进程预算的许可，先归还许可再唤醒，被唤醒的一方因此看得到这次释放。
struct ProcessPermit(Option<OwnedSemaphorePermit>);

impl Drop for ProcessPermit {
    fn drop(&mut self) {
        drop(self.0.take());
        PROCESS_BUDGET_RELEASED.notify_one();
    }
}

pub(crate) struct BytePermits {
    _connection: Option<OwnedSemaphorePermit>,
    _process: Option<ProcessPermit>,
    _shared_process: Option<FrameRetentionLease>,
}

impl BytePermits {
    pub(crate) fn reserve(
        connection: &Arc<Semaphore>,
        process: &Arc<Semaphore>,
        bytes: usize,
    ) -> Result<Self, FrameSendError> {
        let connection = reserve_from(connection, bytes)?;
        let process = reserve_process(process, bytes)?;
        Ok(Self {
            _connection: connection,
            _process: process,
            _shared_process: None,
        })
    }

    pub(crate) fn reserve_frame(
        connection: &Arc<Semaphore>,
        process: &Arc<Semaphore>,
        frame: &ClientFrame,
        wire_bytes: usize,
    ) -> Result<Self, FrameSendError> {
        if matches!(frame, ClientFrame::Bytes(_)) {
            return Self::reserve(connection, process, wire_bytes);
        }
        let retained_bytes = frame.retained_bytes();
        let connection = reserve_from(connection, retained_bytes)?;
        let shared_process = frame.retain_shared_bytes(|bytes| {
            let permit = reserve_process(process, bytes)?;
            Ok(permit.map(|permit| Box::new(permit) as Box<dyn Any + Send + Sync>))
        })?;
        Ok(Self {
            _connection: connection,
            _process: None,
            _shared_process: shared_process,
        })
    }

    pub(super) async fn reserve_wait(
        connection: &Arc<Semaphore>,
        process: &Arc<Semaphore>,
        bytes: usize,
    ) -> Result<Self, FrameSendError> {
        if bytes == 0 {
            return Ok(Self {
                _connection: None,
                _process: None,
                _shared_process: None,
            });
        }
        let bytes = u32::try_from(bytes).map_err(|_| FrameSendError::Full)?;
        let connection = connection
            .clone()
            .acquire_many_owned(bytes)
            .await
            .map_err(|_| FrameSendError::Closed)?;
        // 进程预算不排队：排队的 acquire 会把其他连接陆续释放的许可先划给自己，期间所有 try_send 都拿不到。
        let process = loop {
            let mut released = std::pin::pin!(PROCESS_BUDGET_RELEASED.notified());
            released.as_mut().enable();
            match process.clone().try_acquire_many_owned(bytes) {
                Ok(permit) => break ProcessPermit(Some(permit)),
                Err(TryAcquireError::Closed) => return Err(FrameSendError::Closed),
                Err(TryAcquireError::NoPermits) => {
                    let _ = tokio::time::timeout(PROCESS_BUDGET_RECHECK, released).await;
                }
            }
        };
        Ok(Self {
            _connection: Some(connection),
            _process: Some(process),
            _shared_process: None,
        })
    }
}

fn reserve_process(
    process: &Arc<Semaphore>,
    bytes: usize,
) -> Result<Option<ProcessPermit>, FrameSendError> {
    Ok(reserve_from(process, bytes)?.map(|permit| ProcessPermit(Some(permit))))
}

fn reserve_from(
    budget: &Arc<Semaphore>,
    bytes: usize,
) -> Result<Option<OwnedSemaphorePermit>, FrameSendError> {
    if bytes == 0 {
        return Ok(None);
    }
    let bytes = u32::try_from(bytes).map_err(|_| FrameSendError::Full)?;
    budget
        .clone()
        .try_acquire_many_owned(bytes)
        .map(Some)
        .map_err(|_| FrameSendError::Full)
}
