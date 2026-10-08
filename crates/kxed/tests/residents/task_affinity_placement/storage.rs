use super::*;
use kxed::plugin::PluginManager;
use kxed::task::storage::{SqlTaskStore, SqlTaskStoreConfig};
use kxed_task::{RemoteExecuteError, RemoteExecuteFuture, TaskPlugin, TaskRoute, TaskRouteAdapter};

pub(crate) async fn new() -> Arc<SqlTaskStore> {
    let config = SqlTaskStoreConfig {
        url: "sqlite::memory:".to_owned().into(),
        ..Default::default()
    };
    Arc::new(SqlTaskStore::connect(&config).await.unwrap())
}

pub(crate) async fn receiver(store: Arc<SqlTaskStore>) -> (PluginManager, TaskService) {
    let mut manager = PluginManager::new();
    manager
        .register(
            TaskPlugin::new(TaskSettings::default())
                .with_storage(store)
                .with_adapter(Arc::new(ReceiverOnly)),
        )
        .unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().get::<TaskService>().unwrap();
    (manager, service.as_ref().clone())
}

struct ReceiverOnly;

impl TaskRouteAdapter for ReceiverOnly {
    // 测试固定由 App 领取任务，两个远端只接收真实 Fabric 投递以验证亲和目标。
    fn local_execution_allowed(&self) -> bool {
        false
    }
    fn route(&self, _: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Local
    }
    fn execute_remote(
        &self,
        _: Bytes,
        _: Duration,
        _: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        Box::pin(async { Err(RemoteExecuteError::NotAttempted) })
    }
}
