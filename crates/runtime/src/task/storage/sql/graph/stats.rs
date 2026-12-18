use super::{SqlTaskStore, TaskStoreError};
use crate::task::TaskId;
use sea_orm::ConnectionTrait;

pub(super) struct ChildStats {
    pub terminal: u32,
}

impl SqlTaskStore {
    pub(super) async fn graph_child_stats<C: ConnectionTrait>(
        &self,
        connection: &C,
        id: TaskId,
        incarnation: [u8; 16],
        emitted: u32,
        writing: bool,
    ) -> Result<ChildStats, TaskStoreError> {
        let root = (id, incarnation);
        let summary = self
            .child_summaries(connection, &[root], writing)
            .await?
            .remove(&root)
            .unwrap_or_default();
        summary.verify(emitted)?;
        Ok(ChildStats {
            terminal: summary.terminal,
        })
    }
}
