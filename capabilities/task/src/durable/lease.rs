use super::envelope::{unix_millis, Envelope};
use crate::metrics::{StorageOperation, TaskMetrics};
use crate::storage::{TaskCheckpoint, TaskLease, TaskStore, TaskStoreError};
use crate::TaskStatus;
use std::future::{poll_fn, Future};
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::{Duration, SystemTime};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Renewal {
    Extended,
    Unconfirmed,
    Lost,
}

pub(crate) struct ExecutionLease {
    pub store: Arc<dyn TaskStore>,
    pub token: TaskLease,
    pub revoked: CancellationToken,
    deadline: Mutex<Instant>,
    envelope: Mutex<Envelope>,
    timeout: Duration,
    metrics: Arc<TaskMetrics>,
    failure: Mutex<Option<TaskStoreError>>,
}

impl ExecutionLease {
    pub fn new(
        store: Arc<dyn TaskStore>,
        token: TaskLease,
        envelope: Envelope,
        deadline: Instant,
        timeout: Duration,
        metrics: Arc<TaskMetrics>,
        revoked: CancellationToken,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            token,
            revoked,
            deadline: Mutex::new(deadline),
            envelope: Mutex::new(envelope),
            timeout,
            metrics,
            failure: Mutex::new(None),
        })
    }

    pub fn valid_until(&self) -> Instant {
        *self
            .deadline
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    pub fn is_live(&self) -> bool {
        !self.revoked.is_cancelled() && Instant::now() < self.valid_until()
    }

    pub fn revoke(&self) {
        self.revoked.cancel();
    }

    pub fn failure(&self) -> Option<TaskStoreError> {
        *self
            .failure
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    fn record_failure<T>(&self, result: &Result<T, TaskStoreError>) {
        if let Err(error) = result {
            if !matches!(
                error,
                TaskStoreError::Unavailable | TaskStoreError::CommitUnknown(_)
            ) {
                *self
                    .failure
                    .lock()
                    .unwrap_or_else(|error| error.into_inner()) = Some(*error);
            }
        }
    }

    pub async fn renew(&self, duration: Duration) -> Renewal {
        if !self.is_live() {
            self.revoke();
            return Renewal::Lost;
        }
        // 从请求发出前计时，网络耗时不得被算成额外租期。
        let start = Instant::now();
        let response =
            tokio::time::timeout(self.timeout, self.store.renew(self.token, duration)).await;
        if let Ok(result) = &response {
            self.record_failure(result);
        }
        if !matches!(response, Ok(Ok(_))) {
            self.metrics.record_storage_error(StorageOperation::Renew);
        }
        let transient = matches!(
            response,
            Err(_)
                | Ok(Err(
                    TaskStoreError::Unavailable | TaskStoreError::CommitUnknown(_)
                ))
        );
        if matches!(response, Ok(Ok(true))) && self.is_live() {
            *self
                .deadline
                .lock()
                .unwrap_or_else(|error| error.into_inner()) = start + duration;
            return Renewal::Extended;
        }
        // 未确认的续约不延长本地租期；已确认的租期还没用完时，由调用方稍后重试。
        if transient && self.is_live() {
            return Renewal::Unconfirmed;
        }
        self.revoke();
        Renewal::Lost
    }

    pub async fn begin(&self, attempt: u32) -> bool {
        self.checkpoint(attempt, SystemTime::now(), TaskStatus::Running)
            .await
    }

    pub async fn retry(&self, attempt: u32, delay: Duration) -> Option<Instant> {
        let due = Instant::now().checked_add(delay)?;
        let system_due = SystemTime::now().checked_add(delay)?;
        self.checkpoint(attempt, system_due, TaskStatus::Scheduled)
            .await
            .then_some(due)
    }

    /// 停机打断的 attempt 不是任务自己的失败：清掉 started，下一个 owner 以同一 attempt 重跑而不计次。
    /// 停机先撤销本地租约，这里不看本地租期：记录是否仍归本 token 由存储的租约条件判定。
    pub async fn interrupt(&self) {
        let mut next = self
            .envelope
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        if !next.started {
            return;
        }
        next.started = false;
        let (Ok(input), Ok(due_unix_millis)) = (next.encode(), unix_millis(SystemTime::now()))
        else {
            self.metrics
                .record_storage_error(StorageOperation::Checkpoint);
            return;
        };
        let checkpoint = TaskCheckpoint {
            input,
            due_unix_millis,
            status: TaskStatus::Scheduled,
        };
        let response =
            tokio::time::timeout(self.timeout, self.store.checkpoint(self.token, checkpoint)).await;
        if !matches!(response, Ok(Ok(_))) {
            self.metrics
                .record_storage_error(StorageOperation::Checkpoint);
        }
    }

    async fn checkpoint(&self, attempt: u32, due: SystemTime, status: TaskStatus) -> bool {
        if !self.is_live() {
            self.revoke();
            return false;
        }
        let mut next = self
            .envelope
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        next.attempt = attempt;
        next.started = status == TaskStatus::Running;
        let (Ok(input), Ok(due_unix_millis)) = (next.encode(), unix_millis(due)) else {
            self.metrics
                .record_storage_error(StorageOperation::Checkpoint);
            self.revoke();
            return false;
        };
        let checkpoint = TaskCheckpoint {
            input,
            due_unix_millis,
            status,
        };
        let response =
            tokio::time::timeout(self.timeout, self.store.checkpoint(self.token, checkpoint)).await;
        if let Ok(result) = &response {
            self.record_failure(result);
        }
        if !matches!(response, Ok(Ok(_))) {
            self.metrics
                .record_storage_error(StorageOperation::Checkpoint);
        }
        if matches!(response, Ok(Ok(true))) && self.is_live() {
            *self
                .envelope
                .lock()
                .unwrap_or_else(|error| error.into_inner()) = next;
            return true;
        }
        self.revoke();
        false
    }

    pub async fn guard<F: Future>(&self, future: F) -> Option<F::Output> {
        tokio::pin!(future);
        // SIGSTOP 恢复后先检查租约，再 poll 业务 future，不能依赖续租任务的调度顺序。
        let guarded = poll_fn(|cx| {
            if self.is_live() {
                future.as_mut().poll(cx).map(Some)
            } else {
                self.revoke();
                Poll::Ready(None)
            }
        });
        // 挂起的业务 future 不会被 poll：续租未确认时本地租期一到就要撤销，不能等续租循环的下一次退避醒来。
        let expiry = async {
            loop {
                tokio::time::sleep_until(self.valid_until()).await;
                if !self.is_live() {
                    self.revoke();
                    return;
                }
            }
        };
        tokio::select! {
            biased;
            () = self.revoked.cancelled() => None,
            () = expiry => None,
            value = guarded => value,
        }
    }
}
