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
}
