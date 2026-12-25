use crate::task::storage::SqlTaskStoreConfig;
use crate::task::{TaskPlugin, TaskSettings};
use kxed_core::ConfigLoader;
use kxed_core::command::CommandProcess;
use kxed_core::plugin::PluginManager;

mod cancellation;
mod drain_budget;

/// 命令进程换了工作目录时，相对路径的 SQLite 指向另一份不存在的库：不新建空库，启动失败并写出绝对路径。
#[tokio::test]
async fn a_command_does_not_create_a_missing_relative_task_storage_file() {
    let relative = format!("kxed-command-missing-{}.sqlite", uuid::Uuid::new_v4());
    let config = SqlTaskStoreConfig {
        url: format!("sqlite://{relative}?mode=rwc").into(),
        ..Default::default()
    };
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(ConfigLoader::testing().load().unwrap())
        .unwrap();
    manager.provide_framework_state(CommandProcess).unwrap();
    manager
        .register(TaskPlugin::new(TaskSettings::default()).with_sql_storage(config))
        .unwrap();
    let error = manager
        .boot()
        .await
        .expect_err("a command refuses a missing file")
        .to_string();
    let absolute = std::env::current_dir().unwrap().join(&relative);
    assert!(error.contains(&absolute.display().to_string()), "{error}");
    assert!(error.contains("absolute path"), "{error}");
    assert!(
        !absolute.exists(),
        "the command created {}",
        absolute.display()
    );
}
