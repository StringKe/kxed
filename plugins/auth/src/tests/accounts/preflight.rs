//! `with_accounts` 缺依赖时 `config check` 预检与启动给出同一条配置错误。

use crate::AuthPlugin;
use kxed_core::plugin::{Plugin, PluginId, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;

fn checked(plugins: Vec<PluginId>) -> String {
    let probe = ProcessLocalProbe::new(kxed_core::ConfigLoader::testing().load().unwrap(), plugins);
    AuthPlugin::new()
        .with_accounts()
        .check_config(&probe)
        .expect_err("the check must fail")
        .to_string()
}

async fn started(harness: PluginHarness) -> String {
    let started = harness
        .plugin(AuthPlugin::new().with_accounts())
        .boot()
        .await
        .err()
        .expect("boot must fail");
    assert!(started.is_configuration(), "{started}");
    started.to_string()
}

/// 缺 `SeaOrmPlugin` 时报错点名 `with_accounts`，预检与启动结论相同。
#[tokio::test]
async fn with_accounts_without_seaorm_names_the_facade_features() {
    let checked = checked(Vec::new());
    let started = started(PluginHarness::new()).await;
    assert!(
        checked.contains("AuthPlugin::with_database or with_accounts requires SeaOrmPlugin"),
        "{checked}"
    );
    assert!(started.contains(&checked), "{started}\n{checked}");
}

/// 没有 `app.key` 时账户表无法加密 TOTP 密钥：不拖到第一次启用 TOTP 才以存储故障失败。
#[cfg(feature = "storage-sqlite")]
#[tokio::test]
async fn with_accounts_without_app_key_fails_the_preflight_and_start_alike() {
    use kxed_plugin_seaorm::SeaOrmPlugin;
    let checked = checked(vec![PluginId::of::<SeaOrmPlugin>()]);
    let path = std::env::temp_dir().join(format!("kxed-{}.sqlite", super::unique("no-key")));
    let harness = PluginHarness::new()
        .config_override(
            "database.url",
            format!("sqlite://{}?mode=rwc", path.display()),
        )
        .plugin(SeaOrmPlugin::new());
    let started = started(harness).await;
    let _ = std::fs::remove_file(path);
    assert!(
        checked.contains("AuthPlugin::with_accounts needs app.key"),
        "{checked}"
    );
    assert!(started.contains(&checked), "{started}\n{checked}");
}
