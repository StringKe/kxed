use super::envelope::{unix_millis, Envelope, MAX_HANDOFFS};
use crate::metrics::{StorageOperation, TaskMetrics};
use crate::storage::{TaskCheckpoint, TaskLease, TaskStore, TaskStoreError};
use crate::TaskStatus;
use bytes::Bytes;
use std::future::{poll_fn, Future};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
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
    backoff: Duration,
    metrics: Arc<TaskMetrics>,
    failure: Mutex<Option<TaskStoreError>>,
    stalled: AtomicBool,
    outcome: Mutex<Option<(TaskStatus, Bytes)>>,
    /// 写入 started 或 retry 的检查点没得到确认：它可能已提交，写回时以它为准而不是本地旧信封。
    unconfirmed: Mutex<Option<(Envelope, SystemTime)>>,
}

impl ExecutionLease {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        store: Arc<dyn TaskStore>,
        token: TaskLease,
        envelope: Envelope,
        deadline: Instant,
        timeout: Duration,
        backoff: Duration,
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
            backoff,
            metrics,
            failure: Mutex::new(None),
            stalled: AtomicBool::new(false),
            outcome: Mutex::new(None),
            unconfirmed: Mutex::new(None),
        })
    }

    pub fn checkpoint_unconfirmed(&self) -> bool {
        locked(&self.unconfirmed).is_some()
    }

    /// 检查点在租期内一直只得到瞬时失败：记录释放后领取方要退避，否则立即重领又立即失败。
    pub fn stalled(&self) -> bool {
        self.stalled.load(Ordering::Acquire)
    }

    /// 本机结算的候选结果另存一份：停机会让本机结果台账整体过期，结算方仍要拿它提交终态。
    pub fn offer(&self, status: TaskStatus, wire: Bytes) {
        *self
            .outcome
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some((status, wire));
    }

    pub fn outcome(&self) -> Option<(TaskStatus, Bytes)> {
        self.outcome
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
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
        self.checkpoint(attempt, SystemTime::now(), TaskStatus::Running, true)
            .await
    }

    /// 图 root 的 mapper 与 reducer 同样先记下 started 再运行，`status` 保持 root 当前的图阶段。
    pub async fn mark(&self, attempt: u32, status: TaskStatus, started: bool) -> bool {
        self.checkpoint(attempt, SystemTime::now(), status, started)
            .await
    }

    /// 目标停机或不可达时同一 attempt 写回未开始，延后时间随连续交还次数倍增；次数随记录保存，换 attempt 时清零。
    /// 到达上限时不再写回并返回 false，调用方改按 attempt 超时交给 `RetryPolicy`。
    pub async fn hand_off(&self, attempt: u32, delay: Duration) -> bool {
        let delay = {
            let mut envelope = locked(&self.envelope);
            let released = envelope.handoffs < MAX_HANDOFFS;
            self.metrics.record_handoff(released);
            if !released {
                return false;
            }
            envelope.handoffs += 1;
            delay.saturating_mul(1 << (envelope.handoffs - 1))
        };
        self.retry(attempt, delay).await;
        true
    }

    pub async fn retry(&self, attempt: u32, delay: Duration) -> Option<Instant> {
        let due = Instant::now().checked_add(delay)?;
        let system_due = SystemTime::now().checked_add(delay)?;
        // 停机可能让这次写入来不及发出或确认：先登记，`interrupt` 据此写回 retry 而不是退回旧 attempt。
        *locked(&self.unconfirmed) = Some((self.advance(attempt, false), system_due));
        self.checkpoint(attempt, system_due, TaskStatus::Scheduled, false)
            .await
            .then_some(due)
    }

    /// 停机打断的 attempt 与确认丢失的 begin 都不是任务自己的失败：清掉 started，下一个 owner 以同一 attempt 重跑而不计接管。
    /// 未确认的 retry 原样重写，否则会抹掉已跑完的失败或覆盖已提交的下一次 attempt 与退避。
    /// 停机先撤销本地租约，这里不看本地租期：记录是否仍归本 token 由存储的租约条件判定。
    pub async fn interrupt(&self) {
        let pending = locked(&self.unconfirmed).take();
        let (next, due) = match pending {
            Some((next, due)) if !next.started => (next, due),
            pending => {
                let mut next =
                    pending.map_or_else(|| locked(&self.envelope).clone(), |(next, _)| next);
                if !next.started {
                    return;
                }
                next.started = false;
                (next, SystemTime::now())
            }
        };
        let (Ok(input), Ok(due_unix_millis)) = (next.encode(), unix_millis(due)) else {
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

    async fn checkpoint(
        &self,
        attempt: u32,
        due: SystemTime,
        status: TaskStatus,
        started: bool,
    ) -> bool {
        if !self.is_live() {
            self.revoke();
            return false;
        }
        let next = self.advance(attempt, started);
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
        // 同一检查点重写是幂等的；重试上限取发起时的本地租期，续租成功也不会让慢存储无限拖住这次 attempt。
        // 停机可能在等待确认时丢弃本 future，写入已提交也没有机会补记：发起前先登记，得到确定答复再撤销。
        if started {
            *locked(&self.unconfirmed) = Some((next.clone(), due));
        }
        let limit = self.valid_until();
        let mut uncertain = false;
        loop {
            let write = self.store.checkpoint(self.token, checkpoint.clone());
            let response = tokio::time::timeout(self.timeout, write).await;
            if let Ok(result) = &response {
                self.record_failure(result);
            }
            if !matches!(response, Ok(Ok(_))) {
                self.metrics
                    .record_storage_error(StorageOperation::Checkpoint);
            }
            if matches!(response, Ok(Ok(true))) && self.is_live() {
                *locked(&self.unconfirmed) = None;
                *locked(&self.envelope) = next;
                return true;
            }
            let transient = matches!(
                response,
                Err(_)
                    | Ok(Err(
                        TaskStoreError::Unavailable | TaskStoreError::CommitUnknown(_)
                    ))
            );
            uncertain |= transient || matches!(response, Ok(Ok(true)));
            if !transient || self.revoked.is_cancelled() {
                break;
            }
            if !self.is_live() || Instant::now() + self.backoff >= limit {
                self.stalled.store(true, Ordering::Release);
                break;
            }
            tokio::select! {
                biased;
                () = self.revoked.cancelled() => break,
                () = tokio::time::sleep(self.backoff) => {}
            }
        }
        if !uncertain {
            *locked(&self.unconfirmed) = None;
        }
        self.revoke();
        false
    }

    fn advance(&self, attempt: u32, started: bool) -> Envelope {
        let mut next = locked(&self.envelope).clone();
        if next.attempt != attempt {
            next.handoffs = 0;
        }
        next.attempt = attempt;
        next.started = started;
        next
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

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
