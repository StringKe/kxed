use super::super::condition::excluded_rows;
use super::super::graph::blocked::BlockedChildren;
use super::super::graph::links::{GraphKey, TaskKey};
use super::super::SqlTaskStore;
use sea_orm::sea_query::Cond;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::time::Instant;

/// 与 Cron 扫描排除表同一上限；超出后新发现的损坏行只在发现它的那次领取内跳过。
const MAX_HELD: usize = 1024;

/// 按行隔离领取时无法解码的任务行或受损图 root，在租期内从领取条件中排除，到期后自动恢复重试。
#[derive(Clone, Default)]
pub(in crate::task::storage::sql) struct Quarantine(Arc<Mutex<Held>>);

#[derive(Default)]
struct Held {
    tasks: HashMap<TaskKey, Instant>,
    roots: HashMap<GraphKey, Instant>,
}

impl Quarantine {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub fn hold_task(&self, key: TaskKey) {
        let task_id = key.0.as_str();
        tracing::error!(task_id, "corrupt Task record is skipped by claims");
        let mut held = self.held();
        if held.tasks.len() < MAX_HELD || held.tasks.contains_key(&key) {
            held.tasks.insert(key, Instant::now());
        }
    }

    pub fn hold_root(&self, root: GraphKey) {
        tracing::error!(root_id = %root.0, "corrupt Task graph is skipped by claims");
        let mut held = self.held();
        if held.roots.len() < MAX_HELD || held.roots.contains_key(&root) {
            held.roots.insert(root, Instant::now());
        }
    }

    pub fn holds_task(&self, key: &TaskKey) -> bool {
        self.held().tasks.contains_key(key)
    }

    fn active(&self, hold: Duration) -> (Vec<TaskKey>, Vec<GraphKey>) {
        let now = Instant::now();
        let mut held = self.held();
        held.tasks
            .retain(|_, since| now.duration_since(*since) < hold);
        held.roots
            .retain(|_, since| now.duration_since(*since) < hold);
        (
            held.tasks.keys().cloned().collect(),
            held.roots.keys().copied().collect(),
        )
    }
}

impl SqlTaskStore {
    /// 将隔离期内的任务行及受损图 root 下的全部子任务从领取谓词中排除，使空轮询探测与窗口读取直接跳过它们。
    pub(super) fn without_quarantined(&self, declarations: Cond, hold: Duration) -> Cond {
        let (tasks, roots) = self.quarantine.active(hold);
        let mut condition = Cond::all().add(declarations);
        if !tasks.is_empty() {
            condition = condition.add(excluded_rows(tasks));
        }
        let mut blocked = BlockedChildren::default();
        for root in roots {
            blocked.update(root, Some(0));
        }
        if let Some(unblocked) = self.unblocked_children(&blocked) {
            condition = condition.add(unblocked);
        }
        condition
    }
}
