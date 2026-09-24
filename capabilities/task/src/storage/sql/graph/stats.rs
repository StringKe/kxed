use super::links::summarize;
use super::{SqlTaskStore, TaskStoreError};
use crate::TaskId;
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
    ) -> Result<ChildStats, TaskStoreError> {
        let root = (id, incarnation);
        let links = self.links_by_root(connection, &[root]).await?;
        let tasks = self.child_tasks(connection, &links).await?;
        let summary = summarize(&links, &tasks).remove(&root).unwrap_or_default();
        summary.verify(emitted)?;
        Ok(ChildStats {
            terminal: summary.terminal,
        })
    }
}
