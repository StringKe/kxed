use super::TaskPlugin;
use crate::storage::{TaskStoreLocality, TaskStoreScope};
use kxed_core::plugin::AppState;
use kxed_core::{ProcessLocalUse, ProcessTopology};

impl TaskPlugin {
    pub(super) fn durable(&self) -> bool {
        #[cfg(feature = "storage-sql")]
        if self.sql.is_some() {
            return true;
        }
        #[cfg(feature = "storage-redis")]
        if self.redis.is_some() {
            return true;
        }
        self.store.is_some()
    }

    fn locality(&self) -> TaskStoreLocality {
        #[cfg(feature = "storage-sql")]
        if let Some(config) = &self.sql {
            return config.locality();
        }
        #[cfg(feature = "storage-redis")]
        if self.redis.is_some() {
            return TaskStoreLocality::Shared;
        }
        if self.store.is_some() {
            TaskStoreLocality::CallerDefined
        } else {
            TaskStoreLocality::Memory
        }
    }

    pub(super) fn process_local_uses(&self) -> Vec<ProcessLocalUse> {
        crate::storage::scope::process_local_use(self.locality())
    }

    /// 拒绝放在 build：此时还没有连接存储，不需要回滚。
    pub(super) fn check_cluster_scope(
        &self,
        app_state: &AppState,
    ) -> kxed_core::plugin::PluginResult {
        topology(app_state).check_process_local(&self.process_local_uses())
    }

    pub(super) fn store_scope(&self, app_state: &AppState) -> TaskStoreScope {
        TaskStoreScope::evaluate(self.locality(), &topology(app_state))
    }
}

/// standalone 与 harness 没有 facade 注入的拓扑，按单进程判定。
fn topology(app_state: &AppState) -> ProcessTopology {
    app_state
        .get::<ProcessTopology>()
        .map(|topology| topology.as_ref().clone())
        .unwrap_or_else(ProcessTopology::single_process)
}
