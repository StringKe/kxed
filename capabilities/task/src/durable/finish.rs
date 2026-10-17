use crate::storage::{Inspection, TaskStore, TaskStoreError};
use crate::{TaskId, TaskStatus};
use bytes::Bytes;
use std::time::Duration;
use tokio::time::error::Elapsed;

/// 落库的终态与保留期：声明了死信的类型最终失败或丢失时写成 `Dead`，按死信保留期回收。
pub(crate) fn persisted(
    status: TaskStatus,
    dead_letter: bool,
    settings: &crate::TaskSettings,
) -> (TaskStatus, Duration) {
    match status {
        TaskStatus::Failed | TaskStatus::Lost if dead_letter => {
            (TaskStatus::Dead, settings.dead_letter_retention)
        }
        status => (status, settings.result_ttl),
    }
}

/// 终态计数处同时上报：`failed` 是 `Err` 结算，`dead` 是进入死信，`lost` 是反复接管后放弃。
/// panic 被兜住时已按 `Panic` 上报，由它结算的 `failed` 不报第二条；进入死信仍报 `dead`。
/// 持久任务只在存储 finish 胜出后调用，重领不会重复上报。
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

/// 终态提交的重试记录：结果不明的一次可能已经生效，租约随之消耗，之后的重试只会回 false。
#[derive(Default)]
pub(super) struct FinishAttempts {
    unknown: bool,
}

impl FinishAttempts {
    pub fn observe<T>(&mut self, response: &Result<Result<T, TaskStoreError>, Elapsed>) {
        self.unknown |= matches!(response, Err(_) | Ok(Err(TaskStoreError::CommitUnknown(_))));
    }

    /// 重试回 false 且此前有结果不明的提交时读回记录：终态与结果都等于本机提交的内容，胜出的就是那一次。
    /// 租约过期后另一进程重跑并写入逐字节相同的结果时两边都会计数，这一窗口不做区分。
    pub async fn has_won(
        &self,
        won: bool,
        store: &dyn TaskStore,
        id: TaskId,
        committed: (TaskStatus, &Bytes),
        limit: Duration,
    ) -> bool {
        if won || !self.unknown {
            return won;
        }
        match tokio::time::timeout(limit, store.inspect(id)).await {
            Ok(Ok(Inspection::Found(snapshot))) => {
                snapshot.status == committed.0 && snapshot.result.as_ref() == Some(committed.1)
            }
            _ => false,
        }
    }
}
