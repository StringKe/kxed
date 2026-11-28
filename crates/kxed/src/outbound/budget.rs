//! 出站帧占用的连接与进程字节预算。进程预算的许可释放时唤醒一个等预算的发送方，等待者不按固定间隔轮询。
//! 每帧都会释放许可，没有等待者时只读一次等待计数，不碰 `Notify` 的共享状态。

use kxed_runtime::presence::{ClientFrame, FrameRetentionLease, FrameSendError};
use std::any::Any;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, TryAcquireError};

/// 一次释放只唤醒一个等待者，它要的字节可能仍放不下、别的等待者却放得下，所以另按这个间隔复查。
const PROCESS_BUDGET_RECHECK: Duration = Duration::from_millis(100);

/// 一个进程只有一份出站预算；同进程里的多个测试 runtime 共用它只会多出空唤醒，复查间隔兜住被别人取走的唤醒。
static PROCESS_BUDGET_RELEASED: Notify = Notify::const_new();

/// 正在等进程预算的发送方个数；计数与许可的读写不成对加锁，偶尔漏掉的唤醒由复查间隔兜住。
static PROCESS_BUDGET_WAITERS: AtomicUsize = AtomicUsize::new(0);

/// 进程预算的许可，先归还许可再唤醒，被唤醒的一方因此看得到这次释放。
struct ProcessPermit(Option<OwnedSemaphorePermit>);

impl Drop for ProcessPermit {
    fn drop(&mut self) {
        drop(self.0.take());
        if PROCESS_BUDGET_WAITERS.load(Ordering::SeqCst) > 0 {
            PROCESS_BUDGET_RELEASED.notify_one();
        }
    }
}

/// 等待期间计入 `PROCESS_BUDGET_WAITERS`；future 被取消或提前返回时同样撤销。
struct ProcessBudgetWaiter;

impl ProcessBudgetWaiter {
    fn enter() -> Self {
        PROCESS_BUDGET_WAITERS.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for ProcessBudgetWaiter {
    fn drop(&mut self) {
        PROCESS_BUDGET_WAITERS.fetch_sub(1, Ordering::SeqCst);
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
        fair_share: bool,
    ) -> Result<Self, FrameSendError> {
        if bytes == 0 {
            return Ok(Self {
                _connection: None,
                _process: None,
                _shared_process: None,
            });
        }
        let bytes = u32::try_from(bytes).map_err(|_| FrameSendError::Full)?;
        let connection_budget = connection;
        let connection = connection
            .clone()
            .acquire_many_owned(bytes)
            .await
            .map_err(|_| FrameSendError::Closed)?;
        // 进程预算不排队：排队的 acquire 会把其他连接陆续释放的许可先划给自己，期间所有 try_send 都拿不到。
        let _waiter = ProcessBudgetWaiter::enter();
        let process = loop {
            let mut released = std::pin::pin!(PROCESS_BUDGET_RELEASED.notified());
            released.as_mut().enable();
            let retained = super::CONNECTION_OUTBOUND_BYTE_CAPACITY
                .saturating_sub(connection_budget.available_permits())
                .saturating_sub(bytes as usize);
            if fair_share
                && retained >= super::CONNECTION_OUTBOUND_FAIR_SHARE
                && process.available_permits() < super::PROCESS_OUTBOUND_RESERVE
            {
                let _ = tokio::time::timeout(PROCESS_BUDGET_RECHECK, released).await;
                continue;
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::testing::EVENT_LIMIT;

    /// 许可绕过 `ProcessPermit` 直接归还，等同漏掉的唤醒：等待者只能靠复查间隔拿到预算。
    #[tokio::test]
    async fn a_waiter_whose_wakeup_was_missed_acquires_on_the_recheck() {
        let connection = Arc::new(Semaphore::new(64));
        let process = Arc::new(Semaphore::new(0));
        let others = PROCESS_BUDGET_WAITERS.load(Ordering::SeqCst);
        let waiter = tokio::spawn({
            let (connection, process) = (connection.clone(), process.clone());
            async move {
                BytePermits::reserve_wait(&connection, &process, 16, false)
                    .await
                    .map(drop)
            }
        });
        tokio::time::timeout(EVENT_LIMIT, async {
            while PROCESS_BUDGET_WAITERS.load(Ordering::SeqCst) <= others {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the sender waits for the process budget");
        process.add_permits(16);
        let reserved = tokio::time::timeout(EVENT_LIMIT, waiter)
            .await
            .expect("the recheck picks up budget released without a wakeup");
        assert!(reserved.unwrap().is_ok());
        assert_eq!(process.available_permits(), 16);
    }
}
