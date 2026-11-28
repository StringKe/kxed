use crate::task::context::AttemptControl;
use crate::task::durable::envelope::Envelope;
use crate::task::metrics::StorageOperation;
use crate::task::runtime::RuntimeShared;
use crate::task::storage::{TaskLease, TaskLeaseSnapshot, TaskStore};
use crate::task::{RemoteExecuteRequest, TaskMode, TaskStatus};
use bytes::Bytes;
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
    /// 首次核对租约时把记录里的业务检查点交给 handler 的 `ctx.last_checkpoint`。
    control: Option<Arc<AttemptControl>>,
}

impl RemoteLease {
    pub(crate) fn new(
        store: Arc<dyn TaskStore>,
        token: TaskLease,
        request: RemoteExecuteRequest,
        shared: Arc<RuntimeShared>,
        control: Option<Arc<AttemptControl>>,
    ) -> Self {
        Self {
            store,
            token,
            request,
            shared,
            deadline: Mutex::new(Instant::now()),
            control,
        }
    }

    fn deadline(&self) -> Instant {
        *self
            .deadline
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    async fn observe(&self, limit: Instant) -> Observed {
        let start = Instant::now();
        let read = self.store.observe_lease(self.token);
        let snapshot = match tokio::time::timeout_at(limit, read).await {
            Ok(Ok(Some(snapshot))) => snapshot,
            Ok(Ok(None)) => return Observed::Lost,
            response => {
                self.shared
                    .metrics
                    .record_storage_error(StorageOperation::Inspect);
                // 记录损坏或配置错误重读也不会变：当作租约已失，交还同一 attempt 只会让同一接收端反复失败。
                return match response {
                    Err(_) => Observed::Unknown,
                    Ok(Err(error)) if error.is_transient() => Observed::Unknown,
                    _ => Observed::Lost,
                };
            }
        };
        self.validate(start, snapshot)
            .map_or(Observed::Lost, |(deadline, progress)| {
                Observed::Valid(deadline, progress)
            })
    }

    fn validate(
        &self,
        start: Instant,
        snapshot: TaskLeaseSnapshot,
    ) -> Option<(Instant, Option<Bytes>)> {
        let checkpoint = snapshot.checkpoint;
        let envelope = Envelope::decode(&checkpoint.input).ok()?;
        if checkpoint.status != TaskStatus::Running
            || snapshot.task_type.kind != self.request.kind
            || snapshot.task_type.name != self.request.name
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
        (Instant::now() < deadline).then_some((deadline, envelope.progress))
    }

    pub(crate) async fn guard<F: Future>(&self, future: F) -> Guarded<F::Output> {
        let initial = match self
            .observe(Instant::now() + self.shared.settings.control_timeout())
            .await
        {
            Observed::Valid(initial, progress) => {
                if let Some(control) = &self.control {
                    control.seed(progress);
                }
                initial
            }
            Observed::Unknown => return Guarded::NotStarted,
            Observed::Lost => return Guarded::Stopped,
        };
        *self
            .deadline
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = initial;
        // 协调端每 1/3 租期续租一次，按同等节奏观察即可避免争用连接池；handler 完成时由下方 select 立即返回。
        let cadence = self.shared.settings.storage_lease_duration / 3;
        let watch = async {
            loop {
                let deadline = self.deadline();
                let interval = cadence.min(deadline.saturating_duration_since(Instant::now()) / 3);
                tokio::time::sleep(interval).await;
                if Instant::now() >= deadline {
                    break;
                }
                let limit = deadline.min(Instant::now() + self.shared.settings.control_timeout());
                // 读不到存储时保留上次确认的期限继续跑，到期自然停止；只有确认租约已失才立即停。
                let next = match self.observe(limit).await {
                    Observed::Valid(next, _) => next,
                    Observed::Unknown => continue,
                    Observed::Lost => break,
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
            // 远端进程自暂停恢复后先行校验租期，避免对已到期租约继续轮询就绪的业务 future。
            if Instant::now() >= self.deadline() {
                Poll::Ready(None)
            } else {
                future.as_mut().poll(cx).map(Some)
            }
        });
        tokio::select! {
            biased;
            () = watch => Guarded::Stopped,
            result = guarded => result.map_or(Guarded::Stopped, Guarded::Completed),
        }
    }
}

enum Observed {
    Valid(Instant, Option<Bytes>),
    Lost,
    Unknown,
}

pub(crate) enum Guarded<T> {
    Completed(T),
    /// 首次核对租约时存储不可用，handler 一次也没有被 poll。
    NotStarted,
    Stopped,
}
