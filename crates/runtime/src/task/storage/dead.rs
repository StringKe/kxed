use super::{DeadCount, StoredTaskType, TaskAdmission, TaskStoreError};
use crate::task::{TaskFuture, TaskId};
use kxed_core::audit::Actor;
use std::collections::BTreeMap;

/// 一次死信列表或清理最多处理的条数。
pub const MAX_DEAD_LETTER_PAGE: usize = 256;

/// 死信列表的翻页位置：上一页最后一条的死信时刻与 id，列表按这一对升序。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeadLetterPosition {
    pub dead_unix_ms: i64,
    pub id: TaskId,
}

/// 死信分页查询参数。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeadLetterScan {
    /// 只列出这一声明名字的死信；`None` 列出全部。
    pub name: Option<String>,
    pub after: Option<DeadLetterPosition>,
    pub limit: usize,
}

impl DeadLetterScan {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        if !(1..=MAX_DEAD_LETTER_PAGE).contains(&self.limit) {
            return Err(TaskStoreError::InvalidRecord);
        }
        Ok(())
    }
}

/// 死信列表中的单条摘要记录。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredDeadLetter {
    pub id: TaskId,
    pub task_type: StoredTaskType,
    pub dead_unix_ms: i64,
}

impl StoredDeadLetter {
    pub fn position(&self) -> DeadLetterPosition {
        DeadLetterPosition {
            dead_unix_ms: self.dead_unix_ms,
            id: self.id,
        }
    }
}

/// 死信只能由终态结算写入（`TaskStore::finish` 的 `TaskStatus::Dead`），这里只读、重投与清理。
pub trait DeadLetterStore {
    /// 只返回本 namespace 中未过保留期的死信，按 `(dead_unix_ms, id)` 升序，从 `after` 之后开始。
    fn list_dead(
        &self,
        scan: DeadLetterScan,
    ) -> TaskFuture<'_, Result<Vec<StoredDeadLetter>, TaskStoreError>>;
    /// 在同一原子写入中删除仍处于死信状态的 `id` 并接纳 `replacement`（幂等键随之移交新记录）；若 `id` 非死信或不存在则返回 `false`。
    fn requeue_dead(
        &self,
        id: TaskId,
        replacement: TaskAdmission,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>>;
    /// 把仍是死信的记录的保留期截止到现在，之后由 `prune` 按终态记录回收；返回实际作用的条数。
    fn purge_dead(
        &self,
        ids: Vec<TaskId>,
        actor: Actor,
    ) -> TaskFuture<'_, Result<u64, TaskStoreError>>;
}

/// `TaskStore::dead_census` 的缺省实现：逐页翻完 `list_dead` 再按声明汇总。
pub(super) async fn count_pages<S: DeadLetterStore + Sync + ?Sized>(
    store: &S,
) -> Result<Vec<DeadCount>, TaskStoreError> {
    let mut counts = BTreeMap::<(u64, String, u32), u64>::new();
    let mut after = None;
    loop {
        let scan = DeadLetterScan {
            name: None,
            after,
            limit: MAX_DEAD_LETTER_PAGE,
        };
        let page = store.list_dead(scan).await?;
        let full = page.len() == MAX_DEAD_LETTER_PAGE;
        after = page.last().map(StoredDeadLetter::position);
        for letter in page {
            let declared = letter.task_type;
            *counts
                .entry((declared.kind, declared.name, declared.version))
                .or_default() += 1;
        }
        if !full {
            break;
        }
    }
    Ok(counts
        .into_iter()
        .map(|((key, name, version), dead)| DeadCount {
            key,
            name,
            version,
            dead,
        })
        .collect())
}
