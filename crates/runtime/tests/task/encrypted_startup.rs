//! 独立 binary：这里的 `#[task(encrypted)]` 声明进注册表后，同一 binary 里的每次启动都要配 `app.key`。
//! 缺 `app.key` 时 `config check` 预检与启动给出同一个列出声明名的错误；配好后提交与执行照常。

use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::{PluginHarness, EVENT_LIMIT};
use kxed_core::{AppErr, ConfigLoader};
use kxed_runtime::task::{
    task, AppCtxTasks, NormalTask, TaskCtx, TaskOutcome, TaskPlugin, TaskSettings,
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct SealedNote {
    text: String,
}

#[task(
    encrypted,
    name = "test.encrypted.note",
    max_input = 512,
    max_result = 512
)]
impl NormalTask for SealedNote {
    async fn run(self, _ctx: &TaskCtx) -> Result<String, AppErr> {
        Ok(self.text)
    }
}

/// 固定高熵 64 字节测试主密钥的标准 base64。
fn app_key() -> String {
    "By1TdZ/F4w0nXXOVz+UDPUdts9X/BSNNZ73T9Q8lQ52H7dM1H0WjjefdMxVPpYP9xy1zVb+F480nfVO1j+XDHQ=="
        .to_owned()
}

#[tokio::test]
async fn encrypted_declarations_without_app_key_fail_closed() {
    let plugin = TaskPlugin::new(TaskSettings::default());
    let probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
    let checked = plugin.check_config(&probe).unwrap_err().to_string();
    let booted = PluginHarness::new()
        .plugin(TaskPlugin::new(TaskSettings::default()))
        .boot()
        .await
        .err()
        .unwrap()
        .to_string();
    for error in [&checked, &booted] {
        assert!(error.contains("test.encrypted.note"), "{error}");
        assert!(error.contains("need app.key"), "{error}");
    }
}

#[tokio::test]
async fn encrypted_tasks_run_once_app_key_is_configured() {
    let plugin = TaskPlugin::new(TaskSettings::default());
    let loader = ConfigLoader::testing().with_override("app.key", app_key());
    let probe = ProcessLocalProbe::new(loader.unwrap().load().unwrap(), Vec::new());
    plugin.check_config(&probe).unwrap();
    let mut app = PluginHarness::new()
        .config_override("app.key", app_key())
        .plugin(TaskPlugin::new(TaskSettings::default()))
        .boot()
        .await
        .unwrap();
    let ctx = app.app().clone();
    let handle = ctx
        .submit(SealedNote {
            text: "hello".to_owned(),
        })
        .await
        .unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, handle.outcome())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        outcome.as_ref(),
        &TaskOutcome::Succeeded("hello".to_owned())
    );
    app.shutdown().await.unwrap();
}
