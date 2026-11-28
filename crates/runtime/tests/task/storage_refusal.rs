//! 独立 test binary：`#[task]` 声明进入进程级 registry，放进共用 binary 会让其他内存模式用例一起被拒绝。

use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppErr, ConfigLoader};
use kxed_runtime::task::{
    task, NormalTask, TaskCtx, TaskPlugin, TaskRegisterError, TaskSettings, TaskSpec,
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Deduplicated {
    order_id: u64,
}

#[task(unique = "order:{order_id}", max_input = 64)]
impl NormalTask for Deduplicated {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

/// 显式内存模式下声明了唯一键：`config check` 预检与启动给出同一条点名该声明与 `tasks.storage.url` 的配置错误。
#[tokio::test]
async fn a_declaration_that_needs_storage_fails_the_check_and_the_start_alike() {
    let declared = Deduplicated { order_id: 7 }.unique_key();
    assert_eq!(declared.as_deref(), Some("order:7"));
    let probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
    let checked = TaskPlugin::new(TaskSettings::default())
        .check_config(&probe)
        .unwrap_err()
        .to_string();
    let booted = PluginHarness::new()
        .plugin(TaskPlugin::new(TaskSettings::default()))
        .boot()
        .await
        .err()
        .unwrap();
    assert!(booted.is_configuration(), "{booted}");
    let booted = booted.to_string();
    let key = <Deduplicated as TaskSpec>::KEY;
    let expected = TaskRegisterError::UniqueRequiresDurable { key }.to_string();
    for message in [&checked, &booted] {
        assert!(message.contains(&expected), "{message}");
        assert!(message.contains("Deduplicated"), "{message}");
        assert!(message.contains("tasks.storage.url"), "{message}");
    }
}
