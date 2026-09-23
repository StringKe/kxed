use crate::durable::envelope::Envelope;
use crate::metrics::StorageOperation;
use crate::runtime::RuntimeShared;
use crate::storage::{TaskLease, TaskStore};
use crate::{RemoteExecuteRequest, TaskMode, TaskStatus};
use std::future::{poll_fn, Future};
use std::sync::{Arc, Mutex};
use std::task::Poll;
use tokio::time::Instant;

pub(crate) struct RemoteLease {
    store: Arc<dyn TaskStore>,
    token: TaskLease,
    request: RemoteExecuteRequest,
    shared: Arc<RuntimeShared>,
    deadline: Mutex<Instant>,
}

impl RemoteLease {
    pub(crate) fn new(
        store: Arc<dyn TaskStore>,
        token: TaskLease,
        request: RemoteExecuteRequest,
        shared: Arc<RuntimeShared>,
    ) -> Self {
        Self {
            store,
            token,
            request,
            shared,
            deadline: Mutex::new(Instant::now()),
        }
    }

    fn deadline(&self) -> Instant {
        *self
            .deadline
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    async fn observe(&self, limit: Instant) -> Option<Instant> {
        let start = Instant::now();
        let read = self.store.observe_lease(self.token);
        let snapshot = match tokio::time::timeout_at(limit, read).await {
            Ok(Ok(Some(snapshot))) => snapshot,
            Ok(Ok(None)) => return None,
            _ => {
                self.shared
                    .metrics
                    .record_storage_error(StorageOperation::Inspect);
                return None;
            }
        };
        let checkpoint = snapshot.checkpoint;
        let envelope = Envelope::decode(&checkpoint.input).ok()?;
        if checkpoint.status != TaskStatus::Running
            || snapshot.task_type.kind != self.request.kind
            || snapshot.task_type.identity != self.request.identity
            || snapshot.task_type.version != self.request.version
            || !envelope.started
            || envelope.mode != TaskMode::Normal
            || envelope.attempt != self.request.attempt
            || envelope.payload != self.request.payload
        {
            return None;
        }
        // 使用存储时钟给出的剩余时间，扣除完整请求耗时，不依赖两台机器的墙钟同步。
        let deadline = start.checked_add(snapshot.remaining)?;
        (Instant::now() < deadline).then_some(deadline)
    }

    pub(crate) async fn guard<F: Future>(&self, future: F) -> Option<F::Output> {
        let initial = self
            .observe(Instant::now() + self.shared.settings.control_deadline)
            .await?;
        *self
            .deadline
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = initial;
        let watch = async {
            loop {
                let deadline = self.deadline();
                let interval = self
                    .shared
                    .settings
                    .storage_poll_interval
                    .min(deadline.saturating_duration_since(Instant::now()) / 3);
                tokio::time::sleep(interval).await;
                if Instant::now() >= deadline {
                    break;
                }
                let limit = deadline.min(Instant::now() + self.shared.settings.control_deadline);
                let Some(next) = self.observe(limit).await else {
                    break;
                };
                if Instant::now() >= deadline {
                    break;
                }
                *self
                    .deadline
                    .lock()
                    .unwrap_or_else(|error| error.into_inner()) = next;
            }
        };
        tokio::pin!(future);
        let guarded = poll_fn(|cx| {
            // 远端 SIGSTOP 恢复后先拒绝旧租约，不能先 poll 已经就绪的业务 future。
            if Instant::now() >= self.deadline() {
                Poll::Ready(None)
            } else {
                future.as_mut().poll(cx).map(Some)
            }
        });
        tokio::select! {
            biased;
            () = watch => None,
            result = guarded => result,
        }
    }
}
