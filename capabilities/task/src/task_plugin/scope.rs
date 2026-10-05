use super::TaskPlugin;
use crate::storage::{TaskStoreLocality, TaskStoreScope};
use kxed_core::plugin::AppState;
use kxed_core::ProcessTopology;

impl TaskPlugin {
    /// 返回存储位置与是否已承认按进程分裂；只有自建 SQL 存储带承认位。
    fn locality(&self) -> (TaskStoreLocality, bool) {
        #[cfg(feature = "storage-sql")]
        if let Some(config) = &self.sql {
            return (config.locality(), config.allow_process_local_in_cluster);
        }
        #[cfg(feature = "storage-redis")]
        if self.redis.is_some() {
            return (TaskStoreLocality::Shared, false);
        }
        if self.store.is_some() {
            (TaskStoreLocality::CallerDefined, false)
        } else {
            (TaskStoreLocality::Memory, false)
        }
    }

    /// 拒绝放在 build：此时还没有连接存储，不需要回滚。
    pub(super) fn check_cluster_scope(&self, app_state: &AppState) -> Result<(), String> {
        let (locality, acknowledged) = self.locality();
        match crate::storage::scope::startup_error(locality, &topology(app_state), acknowledged) {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    pub(super) fn store_scope(&self, app_state: &AppState) -> TaskStoreScope {
        let (locality, acknowledged) = self.locality();
        TaskStoreScope::evaluate(locality, &topology(app_state), acknowledged)
    }
}

/// standalone 与 harness 没有 facade 注入的拓扑，按单进程判定。
fn topology(app_state: &AppState) -> ProcessTopology {
    app_state
        .get::<ProcessTopology>()
        .map(|topology| topology.as_ref().clone())
        .unwrap_or_else(ProcessTopology::single_process)
}
