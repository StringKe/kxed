use super::TaskPlugin;
use crate::task::service::MaintenanceSource;
use kxed_core::plugin::{PluginResult, PluginRun};

/// 相对工作目录，与缺省 Task 存储文件 `kxed-tasks.sqlite` 在同一处。
const MAINTENANCE_FILE: &str = "kxed-maintenance";

/// 没有打开 Task 存储时维护状态的去处。
#[derive(Default)]
pub(super) enum Fallback {
    #[default]
    None,
    File,
    #[cfg(feature = "task-sql")]
    Database(
        Box<crate::task::storage::SqlTaskStoreConfig>,
        Option<crate::task::storage::SqlTaskStore>,
    ),
}

impl TaskPlugin {
    /// 未启用持久化任务存储时，通过工作目录下的 `kxed-maintenance` 文件承载 `down` 与 `up` 维护开关；启用存储时统一写入共享控制表。
    pub fn with_local_maintenance(mut self) -> Self {
        self.maintenance = Fallback::File;
        self
    }

    /// 未启用持久化任务存储时，使用指定 SQL 数据库中的单连接共享控制表 `kxed_task_control` 承载维护开关（每秒轮询一次，不创建任务表）。
    #[cfg(feature = "task-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "task-sql")))]
    pub fn with_maintenance_storage(
        mut self,
        mut config: crate::task::storage::SqlTaskStoreConfig,
    ) -> Self {
        config.max_connections = 1;
        self.maintenance = Fallback::Database(Box::new(config), None);
        self
    }

    pub(super) async fn open_maintenance(&mut self, ctx: &PluginRun) -> PluginResult {
        #[cfg(feature = "task-sql")]
        if !self.durable() {
            if let Fallback::Database(config, store) = &mut self.maintenance {
                if let Some(tables) = &self.tables {
                    config.tables = tables.clone();
                }
                if kxed_core::command::CommandProcess::is_active(&ctx.app_state()) {
                    if let Some(file) = config.missing_relative_file() {
                        return Err(format!("maintenance storage file {} does not exist: database.url is a SQLite path relative to the working directory, and a command does not create an empty database; run it in the service's working directory or set an absolute path", file.display()).into());
                    }
                }
                let opened = crate::task::storage::SqlTaskStore::connect_control(config)
                    .await
                    .map_err(|error| error.to_string())?;
                *store = Some(opened);
            }
        }
        let _ = ctx;
        Ok(())
    }

    pub(super) fn maintenance_source(&self) -> MaintenanceSource {
        if self.durable() {
            return MaintenanceSource::default();
        }
        match &self.maintenance {
            Fallback::None => MaintenanceSource::default(),
            Fallback::File => MaintenanceSource {
                file: Some(MAINTENANCE_FILE.into()),
                store: None,
            },
            #[cfg(feature = "task-sql")]
            Fallback::Database(_, store) => MaintenanceSource {
                file: None,
                store: store
                    .as_ref()
                    .map(|store| std::sync::Arc::new(store.clone()) as _),
            },
        }
    }

    /// 关池要等在途的回池探测让出连接，探测最迟在 `connect_timeout` 后断开。
    pub(super) async fn close_maintenance(&mut self) -> Result<(), String> {
        #[cfg(feature = "task-sql")]
        if let Fallback::Database(config, store) = &mut self.maintenance {
            if let Some(store) = store.take() {
                let budget = config.connect_timeout + super::budget::STORE_CLOSE_FLOOR;
                return tokio::time::timeout(budget, store.close())
                    .await
                    .map_err(|_| "maintenance storage close timed out".to_owned())
                    .and_then(|result| result.map_err(|error| error.to_string()));
            }
        }
        Ok(())
    }
}
