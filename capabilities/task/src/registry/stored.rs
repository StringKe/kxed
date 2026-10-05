use super::Registry;
use crate::durable::graph::capacity::{accepts, reservation};
use crate::storage::StoredTaskType;
use crate::{TaskMode, TaskSettings};

impl Registry {
    pub(crate) fn stored_graph_claim(
        &self,
        settings: &TaskSettings,
    ) -> (Vec<StoredTaskType>, usize) {
        let entries = self.0.read().unwrap_or_else(|error| error.into_inner());
        let mut declarations = Vec::new();
        let mut bytes = 0;
        for (kind, entry) in entries
            .iter()
            .filter(|(_, entry)| entry.mode != TaskMode::Normal)
        {
            let Some(child) = entry.runner.child_spec() else {
                continue;
            };
            if !accepts(
                settings,
                entry.max_input_bytes,
                entry.max_result_bytes,
                &child,
            ) {
                continue;
            }
            let Some(reserved) = reservation(
                entry.max_input_bytes,
                entry.max_result_bytes,
                &child,
                settings.graph_per_root_children,
            ) else {
                continue;
            };
            bytes = bytes.max(reserved);
            declarations.push(StoredTaskType {
                kind: *kind,
                identity: entry.identity.to_owned(),
                version: entry.version,
            });
        }
        (declarations, bytes)
    }

    /// 属于 `queue` 的 Normal 声明，一条队列 lane 只领取这些。
    pub(crate) fn queue_declarations(&self, queue: &str) -> Vec<StoredTaskType> {
        self.0
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .filter(|(_, entry)| entry.runner.queue() == Some(queue))
            .map(|(kind, entry)| StoredTaskType {
                kind: *kind,
                identity: entry.identity.to_owned(),
                version: entry.version,
            })
            .collect()
    }
}
