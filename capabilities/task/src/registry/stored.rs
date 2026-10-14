use super::Registry;
use crate::durable::graph::capacity::{accepts, reservation};
use crate::storage::{ClaimLimit, StoredTaskType};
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
                name: entry.identity.to_owned(),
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
                name: entry.identity.to_owned(),
                version: entry.version,
            })
            .collect()
    }

    /// `declarations` 里声明了限速或全局并发的那些，按主名分组：别名记录与主名共用一份限额。
    pub(crate) fn claim_limits(&self, declarations: &[StoredTaskType]) -> Vec<ClaimLimit> {
        let entries = self.0.read().unwrap_or_else(|error| error.into_inner());
        let mut limits: Vec<ClaimLimit> = Vec::new();
        for declaration in declarations {
            let Some(entry) = entries.get(&declaration.kind) else {
                continue;
            };
            if entry.mode != TaskMode::Normal
                || (entry.rate.is_none() && entry.global_concurrency.is_none())
            {
                continue;
            }
            match limits
                .iter_mut()
                .find(|limit| limit.group == entry.primary_key)
            {
                Some(limit) => limit.declarations.push(declaration.clone()),
                None => limits.push(ClaimLimit {
                    group: entry.primary_key,
                    declarations: vec![declaration.clone()],
                    rate: entry.rate,
                    global_concurrency: entry.global_concurrency,
                }),
            }
        }
        limits
    }
}
