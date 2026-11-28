#[cfg(all(test, feature = "task-sqlite"))]
mod tests;
mod watch;

use crate::task::capacity::{ByteLease, BytePool};
use crate::task::runtime::{InflightGuard, RuntimeShared};
use crate::task::storage::{TaskAdmission, TaskStore, TaskStoreError};
use crate::task::{CancellationToken, TaskFuture, TaskId, TaskMode, TaskSettings, TaskSubmitError};
use futures_util::{stream::FuturesUnordered, StreamExt};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot, OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken as StopToken;

pub(crate) struct LinkedCancellation {
    sender: mpsc::Sender<Request>,
    slots: Arc<Semaphore>,
    bytes: BytePool,
    stop: StopToken,
}

pub(crate) struct Reservation {
    _slot: OwnedSemaphorePermit,
    bytes: ByteLease,
}

pub(crate) struct Request {
    admission: TaskAdmission,
    mode: TaskMode,
    cancellation: CancellationToken,
    deadline: Instant,
    reservation: Reservation,
    inflight: InflightGuard,
    reply: oneshot::Sender<Result<TaskId, TaskSubmitError>>,
}

impl LinkedCancellation {
    pub fn new(settings: &TaskSettings, stop: StopToken) -> (Self, mpsc::Receiver<Request>) {
        let (sender, receiver) = mpsc::channel(settings.result_items);
        (
            Self {
                sender,
                slots: Arc::new(Semaphore::new(settings.result_items)),
                bytes: BytePool::new(settings.ready_bytes),
                stop,
            },
            receiver,
        )
    }

    pub async fn reserve(
        &self,
        bytes: usize,
        token: &CancellationToken,
        deadline: Instant,
    ) -> Result<Reservation, TaskSubmitError> {
        let reserve = async {
            let slot = self
                .slots
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| TaskSubmitError::Closed)?;
            let bytes = self.bytes.acquire(bytes).await?;
            Ok(Reservation { _slot: slot, bytes })
        };
        tokio::select! {
            biased;
            () = self.stop.cancelled() => Err(TaskSubmitError::Closed),
            () = token.cancelled() => Err(TaskSubmitError::CancelledBeforeAdmission),
            result = tokio::time::timeout_at(deadline, reserve) => result.map_err(|_| TaskSubmitError::AdmissionTimeout)?,
        }
    }

    pub fn admit(
        &self,
        admission: TaskAdmission,
        mode: TaskMode,
        cancellation: CancellationToken,
        deadline: Instant,
        reservation: Reservation,
        inflight: InflightGuard,
    ) -> Result<oneshot::Receiver<Result<TaskId, TaskSubmitError>>, TaskSubmitError> {
        let (reply, receiver) = oneshot::channel();
        let request = Request {
            admission,
            mode,
            cancellation,
            deadline,
            reservation,
            inflight,
            reply,
        };
        self.sender
            .try_send(request)
            .map_err(|_| TaskSubmitError::Closed)?;
        Ok(receiver)
    }
}

pub(super) async fn run(
    mut receiver: mpsc::Receiver<Request>,
    store: Arc<dyn TaskStore>,
    shared: Arc<RuntimeShared>,
    signals: Arc<super::signals::Signals>,
    stop: StopToken,
) -> Result<(), TaskStoreError> {
    let mut pending: FuturesUnordered<TaskFuture<'static, ()>> = FuturesUnordered::new();
    loop {
        tokio::select! {
            biased;
            () = stop.cancelled() => break,
            Some(()) = pending.next(), if !pending.is_empty() => {},
            request = receiver.recv() => {
                let Some(request) = request else { return Ok(()); };
                pending.push(Box::pin(watch::admit(request, store.clone(), shared.clone(), signals.clone(), stop.clone())));
            }
        }
    }
    // 通道里还没取出的请求确定没有写入，按关闭回复；随 receiver 丢弃会让调用方误报提交未知。
    receiver.close();
    while let Ok(request) = receiver.try_recv() {
        let _ = request.reply.send(Err(TaskSubmitError::Closed));
    }
    // 停机前已经触发的关联取消仍要落库；未触发的监听随停机返回，整体以控制时限为界。
    let drain = async { while pending.next().await.is_some() {} };
    let _ = tokio::time::timeout(shared.settings.control_timeout(), drain).await;
    Ok(())
}
