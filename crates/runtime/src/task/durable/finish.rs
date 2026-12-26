use crate::task::codec::decode_payload;
use crate::task::registry::ErasedRunner;
use crate::task::service::dead::describe_with;
use crate::task::storage::{Inspection, TaskStore, TaskStoreError};
use crate::task::{TaskId, TaskStatus};
use bytes::Bytes;
use std::panic::AssertUnwindSafe;
use std::time::Duration;
use tokio::time::error::Elapsed;

/// 落库的终态与保留期：声明了死信的类型最终失败或丢失时写成 `Dead`，按死信保留期回收。
pub(crate) fn persisted(
    status: TaskStatus,
    dead_letter: bool,
    settings: &crate::task::TaskSettings,
) -> (TaskStatus, Duration) {
    match status {
        TaskStatus::Failed | TaskStatus::Lost if dead_letter => {
            (TaskStatus::Dead, settings.dead_letter_retention)
        }
        status => (status, settings.result_ttl),
    }
}

/// 在存储 `finish` 胜出后上报异常终态（`failed`、`dead`、`lost`）；由 panic 结算的 `failed` 已按 `Panic` 单独上报，仅在进入死信时补报 `dead`。
pub(crate) fn report_settled(name: &str, status: TaskStatus, panicked: bool) {
    let reported = match status {
        TaskStatus::Failed => !panicked,
        TaskStatus::Dead | TaskStatus::Lost => true,
        _ => false,
    };
    if reported {
        kxed_core::report::report_error(|| {
            kxed_core::report::ErrorEvent::new(kxed_core::report::ErrorOrigin::Task {
                name: name.to_owned(),
                status: status.as_str(),
            })
        });
    }
}

/// 已经提交终态的 Task，`wire` 是写下的结果。
pub(crate) struct SettledTask<'a> {
    pub id: TaskId,
    pub name: &'static str,
    pub status: TaskStatus,
    pub panicked: bool,
    pub runner: &'a dyn ErasedRunner,
    pub wire: &'a [u8],
}

impl SettledTask<'_> {
    /// 上报异常终态；没有登记 reporter 时写一条 `error` 日志。panic 的那次 attempt 已由 `TaskMetrics::record_panic` 写过，这里不再写。
    pub fn report(&self) {
        report_settled(self.name, self.status, self.panicked);
        let failed = matches!(
            self.status,
            TaskStatus::Failed | TaskStatus::Dead | TaskStatus::Lost
        );
        if !failed || self.panicked || kxed_core::report::is_reporting() {
            return;
        }
        // 业务错误的解码与 `Display` 是用户代码，在这里 panic 会带走调度循环。
        let failure = std::panic::catch_unwind(AssertUnwindSafe(|| {
            describe_with(self.wire, |_, error| {
                self.runner.business_failure(error).map_or_else(
                    || (None, decode_payload::<String>(error).ok()),
                    |(code, message)| (Some(code), Some(message)),
                )
            })
        }))
        .ok()
        .flatten();
        tracing::error!(
            task_id = %self.id,
            name = self.name,
            status = self.status.as_str(),
            code = failure.as_ref().map(|failure| failure.code),
            error = failure
                .as_ref()
                .map_or("Task failure is unreadable", |failure| &failure.message),
            "Task failed"
        );
    }
}

/// 终态提交的重试记录：结果不明的一次可能已经生效，租约随之消耗，之后的重试只会回 false。
#[derive(Default)]
pub(super) struct FinishAttempts {
    unknown: bool,
}

impl FinishAttempts {
    pub fn observe<T>(&mut self, response: &Result<Result<T, TaskStoreError>, Elapsed>) {
        self.unknown |= matches!(response, Err(_) | Ok(Err(TaskStoreError::CommitUnknown(_))));
    }

    /// 应答丢失后核对完成代次以防另一 owner 写入相同结果导致重复计数；自定义存储未提供完成代次时按终态与结果字节比对。
    pub async fn has_won(
        &self,
        won: bool,
        store: &dyn TaskStore,
        lease: crate::task::storage::TaskLease,
        committed: (TaskStatus, &Bytes),
        limit: Duration,
    ) -> bool {
        if won || !self.unknown {
            return won;
        }
        match tokio::time::timeout(limit, store.inspect(lease.id)).await {
            Ok(Ok(Inspection::Found(snapshot))) => {
                snapshot.status == committed.0
                    && snapshot.result.as_ref() == Some(committed.1)
                    && snapshot
                        .settled_generation
                        .is_none_or(|generation| generation == lease.generation)
            }
            _ => false,
        }
    }
}
