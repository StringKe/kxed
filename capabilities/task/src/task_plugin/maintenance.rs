use super::TaskPlugin;
use crate::TaskService;
use kxed_core::plugin::{PluginResult, PluginRun};

/// 相对工作目录，与缺省 Task 存储文件 `kxed-tasks.sqlite` 在同一处。
const MAINTENANCE_FILE: &str = "kxed-maintenance";

/// 没有打开 Task 存储时维护状态的去处。
#[derive(Default)]
pub(super) enum Fallback {
    #[default]
    None,
    File,
    #[cfg(feature = "storage-sql")]
    Database(
        Box<crate::storage::SqlTaskStoreConfig>,
        Option<crate::storage::SqlTaskStore>,
    ),
}

impl TaskPlugin {
    /// 没有打开 Task 存储时，`down` 与 `up` 写工作目录下的 `kxed-maintenance` 文件，服务进程每个轮询间隔读它；
    /// 打开了存储时维护状态照旧存在共享控制行里。默认 assembly 在没有业务库、Task 存储也不是内存 SQLite 时打开它。
    pub fn with_local_maintenance(mut self) -> Self {
        self.maintenance = Fallback::File;
        self
    }

    /// 没有打开 Task 存储时，维护状态写进这个 SQL 库的共享控制表 `kxed_task_control`：只建这一张表，不建 Task 表、不领取 Task，
    /// 连接池只用 1 条连接，服务进程每秒读一次这张表、不随 `tasks.storage.poll_interval`。默认 assembly 用它把业务库 `database.url` 当作维护状态的共享存储。
    #[cfg(feature = "storage-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
    pub fn with_maintenance_storage(
        mut self,
        mut config: crate::storage::SqlTaskStoreConfig,
    ) -> Self {
        config.max_connections = 1;
        self.maintenance = Fallback::Database(Box::new(config), None);
        self
    }

    pub(super) async fn open_maintenance(&mut self, ctx: &PluginRun) -> PluginResult {
        #[cfg(feature = "storage-sql")]
        if !self.durable() {
            if let Fallback::Database(config, store) = &mut self.maintenance {
                if kxed_core::command::CommandProcess::is_active(&ctx.app_state()) {
                    if let Some(file) = config.missing_relative_file() {
                        return Err(format!("maintenance storage file {} does not exist: database.url is a SQLite path relative to the working directory, and a command does not create an empty database; run it in the service's working directory or set an absolute path", file.display()).into());
                    }
                }
                let opened = crate::storage::SqlTaskStore::connect_control(config)
                    .await
                    .map_err(|error| error.to_string())?;
                *store = Some(opened);
            }
        }
        let _ = ctx;
        Ok(())
    }

    pub(super) fn attach_maintenance(&self, service: &TaskService) {
        if self.durable() {
            return;
        }
        match &self.maintenance {
            Fallback::None => {}
            Fallback::File => service.attach_maintenance_file(MAINTENANCE_FILE.into()),
            #[cfg(feature = "storage-sql")]
            Fallback::Database(_, store) => {
                if let Some(store) = store {
                    service.attach_maintenance_store(std::sync::Arc::new(store.clone()));
                }
            }
        }
    }

    /// 关池要等在途的回池探测让出连接，探测最迟在 `connect_timeout` 后断开。
    pub(super) async fn close_maintenance(&mut self) -> Result<(), String> {
        #[cfg(feature = "storage-sql")]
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
