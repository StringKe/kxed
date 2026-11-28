//! 同一个 binary 里两个派生类型声明同一个组名：`config check` 预检与启动给出同一条配置错误。
//! 单独成一个测试 binary，同名登记不影响其他用例。

use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use kxed_plugins::seaorm::SeaOrmPlugin;
use kxed_plugins::settings::{SettingsGroup, SettingsPlugin};
use serde::{Deserialize, Serialize};

#[derive(SettingsGroup, Serialize, Deserialize, Default)]
#[settings(name = "billing")]
struct Billing {
    trial_days: u32,
}

#[derive(SettingsGroup, Serialize, Deserialize, Default)]
#[settings(name = "billing")]
struct Invoicing {
    prefix: String,
}

#[tokio::test]
async fn two_groups_with_one_name_fail_the_config_check_and_the_start() {
    let probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
    let checked = SettingsPlugin::new()
        .check_config(&probe)
        .expect_err("two types share the group name");
    assert!(checked.is_configuration(), "{checked}");
    for type_name in ["Billing", "Invoicing", "`billing`"] {
        assert!(checked.to_string().contains(type_name), "{checked}");
    }

    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("settings.db").display()
    );
    let harness = PluginHarness::new()
        .config_override("database.url", url.as_str())
        .plugin(SeaOrmPlugin::new())
        .plugin(SettingsPlugin::new());
    let error = match harness.boot().await {
        Ok(mut running) => {
            running.shutdown().await.unwrap();
            panic!("boot must fail closed");
        }
        Err(error) => error,
    };
    assert!(error.is_configuration(), "{error}");
    assert!(error.to_string().contains("`billing`"), "{error}");
}
