use super::TaskService;
use crate::task::storage::{ForeignFormatRecord, StatusCount, MAX_FOREIGN_FORMAT_PAGE};
use crate::task::{TaskControlError, TaskStatus};
use std::collections::BTreeMap;

/// 持久存储里一个声明（按 `name`）未结束的记录数，`unfinished` 是六个状态之和；Redis 存储不计入被 Map 并发上限挡住、暂未入队的 child。
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub struct TaskBacklog {
    pub name: String,
    pub unfinished: u64,
    /// 按时刻排期（延迟提交、Cron 触发）且还没被领取的记录，含已到期与未到期的。
    pub scheduled: u64,
    /// `scheduled` 里 `due_unix_ms` 已到期、可以被立刻领取的条数。
    pub due: u64,
    /// 立即提交或执行后放回、等待领取的记录。
    pub queued: u64,
    pub running: u64,
    pub mapping: u64,
    pub waiting_children: u64,
    pub reducing: u64,
}

impl TaskBacklog {
    /// 还有本进程能立刻领取或正在执行的记录：已到期的 `scheduled`、`queued` 与执行中的各状态都算，未到期的延迟提交与尚未到期的 Cron occurrence 不算。`TestApp::drain_tasks` 用它判断积压是否真的清空。
    pub fn has_active_work(&self) -> bool {
        self.due + self.queued + self.running + self.mapping + self.waiting_children + self.reducing
            > 0
    }

    fn add(&mut self, status: TaskStatus, records: u64, due: u64) {
        if status == TaskStatus::Scheduled {
            self.due += due;
        }
        let slot = match status {
            TaskStatus::Scheduled => &mut self.scheduled,
            TaskStatus::Queued => &mut self.queued,
            TaskStatus::Running => &mut self.running,
            TaskStatus::Mapping => &mut self.mapping,
            TaskStatus::WaitingChildren => &mut self.waiting_children,
            TaskStatus::Reducing => &mut self.reducing,
            _ => return,
        };
        *slot += records;
        self.unfinished += records;
    }
}

impl TaskService {
    /// 按声明与状态统计共享存储里的积压，各进程读到同一结论，供运维接口与定时采样使用。SQL 存储是一次聚合查询；Redis 存储按页逐条读记录状态，耗时随积压线性增长。内存模式没有持久记录，返回空列表；本进程负载看 `kxed_task_*` 指标。
    /// 整次普查受 `storage_startup_timeout`（`tasks.storage.startup_timeout`）约束，超过时返回 [`TaskControlError::Timeout`]。
    pub async fn backlog(&self) -> Result<Vec<TaskBacklog>, TaskControlError> {
        let Some(durable) = self.inner.durable.get() else {
            return Ok(Vec::new());
        };
        // 普查不持有租约，不受为续租设的 `control_timeout` 约束；与启动时的名字普查同用整表扫描预算。
        let counts = tokio::time::timeout(
            self.inner.settings.storage_startup_timeout,
            durable.store.status_census(),
        )
        .await
        .map_err(|_| TaskControlError::Timeout)?
        .map_err(TaskControlError::Storage)?;
        Ok(aggregate(counts))
    }

    /// 本进程自启动起结算为 `status` 的记录数，供 `TestApp::drain_tasks` 汇总；持久 Task 只在存储 finish 胜出时计入。
    #[cfg(feature = "testing")]
    #[doc(hidden)]
    pub fn settled_total(&self, status: TaskStatus) -> u64 {
        self.inner.runtime.metrics.terminal_total(status)
    }

    /// 共享存储里本版本读不懂信封格式的未结束记录，至多 `limit` 条（上限 `MAX_FOREIGN_FORMAT_PAGE`）。
    /// 写入它们的 binary 已被替换时没有进程会执行它们，运维据此逐条或批量取消。内存模式返回空列表；受 `storage_startup_timeout` 约束，存储不支持这项查询时返回 [`TaskControlError::Storage`]。
    pub async fn foreign_format_records(
        &self,
        limit: usize,
    ) -> Result<Vec<ForeignFormatRecord>, TaskControlError> {
        let Some(durable) = self.inner.durable.get() else {
            return Ok(Vec::new());
        };
        let readable = crate::task::durable::envelope::READABLE_ENVELOPE_FORMATS;
        let limit = limit.min(MAX_FOREIGN_FORMAT_PAGE);
        tokio::time::timeout(
            self.inner.settings.storage_startup_timeout,
            durable.store.foreign_format_records(readable, limit),
        )
        .await
        .map_err(|_| TaskControlError::Timeout)?
        .map_err(TaskControlError::Storage)
    }

    /// 共享存储里 `T` 主名与别名下未结束记录的输入，至多 `limit` 条，第二项为是否凑满了 `limit`；供启动扫描，运行时不调用。
    /// 读不懂信封或输入的记录跳过。内存模式返回空列表；受 `storage_startup_timeout` 约束。
    #[doc(hidden)]
    pub async fn unfinished_inputs<T: crate::task::TaskSpec>(
        &self,
        limit: usize,
    ) -> Result<(Vec<T>, bool), TaskControlError> {
        let Some(durable) = self.inner.durable.get() else {
            return Ok((Vec::new(), false));
        };
        let read = async {
            let mut records = Vec::new();
            for name in std::iter::once(T::NAME).chain(T::ALIASES.iter().copied()) {
                let left = limit - records.len();
                records.extend(
                    durable
                        .store
                        .unfinished_named(name.to_owned(), left)
                        .await?,
                );
                if records.len() >= limit {
                    break;
                }
            }
            Ok(records)
        };
        let records = tokio::time::timeout(self.inner.settings.storage_startup_timeout, read)
            .await
            .map_err(|_| TaskControlError::Timeout)?
            .map_err(TaskControlError::Storage)?;
        let full = records.len() >= limit;
        let inputs = records
            .iter()
            .filter_map(|record| {
                let envelope =
                    crate::task::durable::envelope::Envelope::decode(&record.admission.input);
                let payload =
                    crate::task::sealed::open::<T>(&self.inner.runtime.app, envelope.ok()?.payload);
                crate::task::codec::decode_payload::<T>(&payload.ok()?).ok()
            })
            .collect();
        Ok((inputs, full))
    }
}

fn aggregate(counts: Vec<StatusCount>) -> Vec<TaskBacklog> {
    let mut declarations: BTreeMap<(u64, String), TaskBacklog> = BTreeMap::new();
    for count in counts {
        declarations
            .entry((count.key, count.name.clone()))
            .or_insert_with(|| TaskBacklog {
                name: count.name.clone(),
                ..TaskBacklog::default()
            })
            .add(count.status, count.records, count.due);
    }
    let mut backlog: Vec<TaskBacklog> = declarations.into_values().collect();
    backlog.sort();
    backlog
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(key: u64, status: TaskStatus, records: u64) -> StatusCount {
        StatusCount {
            key,
            name: format!("task-{key}"),
            version: 1,
            status,
            records,
            due: 0,
        }
    }

    #[test]
    fn rows_of_one_declaration_fold_into_per_status_fields_and_a_total() {
        let backlog = aggregate(vec![
            count(2, TaskStatus::Running, 1),
            count(1, TaskStatus::Scheduled, 4),
            count(1, TaskStatus::Queued, 2),
            count(1, TaskStatus::WaitingChildren, 1),
        ]);
        assert_eq!(backlog.len(), 2);
        let first = &backlog[0];
        assert_eq!(first.name, "task-1");
        assert_eq!(
            (
                first.scheduled,
                first.due,
                first.queued,
                first.running,
                first.waiting_children,
                first.unfinished
            ),
            (4, 0, 2, 0, 1, 7)
        );
        assert_eq!((backlog[1].running, backlog[1].unfinished), (1, 1));
    }

    /// 到期的 `Scheduled` 只计入 `due`，未到期的只让 `scheduled` 增长；只有前者让积压算作待执行。
    #[test]
    fn due_scheduled_records_are_the_ones_with_active_work() {
        let waiting = aggregate(vec![StatusCount {
            due: 0,
            ..count(1, TaskStatus::Scheduled, 3)
        }]);
        let ready = aggregate(vec![StatusCount {
            due: 3,
            ..count(1, TaskStatus::Scheduled, 3)
        }]);
        assert_eq!((waiting[0].scheduled, waiting[0].due), (3, 0));
        assert!(!waiting[0].has_active_work());
        assert_eq!((ready[0].scheduled, ready[0].due), (3, 3));
        assert!(ready[0].has_active_work());
    }
}
