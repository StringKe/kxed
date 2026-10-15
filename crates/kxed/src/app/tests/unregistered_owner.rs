use super::super::config_check_tests::{runtime_with, start_outcome};
use crate::App;
use kxed_core::AppCtxAccess as _;
use serde_json::json;

#[derive(serde::Deserialize)]
struct PluginOwned {
    limit: u32,
}

impl kxed_core::ConfigSection for PluginOwned {
    const NAMESPACE: &'static str = "plugin_owned";
}

struct OwnerPlugin;

impl crate::plugin::Plugin for OwnerPlugin {
    async fn start(&mut self, ctx: crate::plugin::PluginRun) -> crate::plugin::PluginResult {
        ctx.config::<PluginOwned>()
            .map(|owned| assert_eq!(owned.limit, 1))
    }
}

// 带 `cluster_consistent`：预检取指纹时会读这个键，读取不能让 section 被算作应用自用。
kxed_core::config_section!(
    PluginOwned,
    plugins = [OwnerPlugin],
    cluster_consistent = ["limit"]
);

struct Limit(u32);

fn strict_with_limit() -> [(&'static str, serde_json::Value); 2] {
    [
        ("config.strict", json!(true)),
        ("plugin_owned.limit", json!(1)),
    ]
}

const EXPECTED: &str = "read by plugins this App does not register: plugin_owned (OwnerPlugin)";

/// 配了 plugin 的 section 却没注册它：预检与 start 报同一条并给出改法；`config.strict = false` 时只告警。
#[tokio::test]
async fn a_configured_section_without_its_plugin_fails_the_check_and_start() {
    let valid = strict_with_limit();
    let report = App::new().config(runtime_with(&valid)).check_config();
    let reported = report
        .errors
        .iter()
        .filter(|error| error.contains(EXPECTED));
    assert_eq!(reported.count(), 1, "{report}");
    assert!(report.unclaimed.is_empty(), "{report}");
    let error = start_outcome(App::new().config(runtime_with(&valid)))
        .await
        .unwrap_err();
    assert!(error.contains(EXPECTED), "{error}");

    let lenient = [
        ("config.strict", json!(false)),
        ("plugin_owned.limit", json!(1)),
    ];
    let report = App::new().config(runtime_with(&lenient)).check_config();
    assert!(report.is_ok(), "{report}");
    start_outcome(App::new().config(runtime_with(&lenient)))
        .await
        .expect("config.strict = false only warns");
}

/// `App::config_rule` 或 `provide_with` 的闭包读过一次即算应用自用，预检与 start 都通过。
#[tokio::test]
async fn a_section_the_app_reads_is_its_own() {
    let valid = strict_with_limit();
    let checked = || {
        App::new()
            .config(runtime_with(&valid))
            .config_rule(|config| {
                config.config::<PluginOwned>()?;
                Ok(())
            })
    };
    let report = checked().check_config();
    assert!(report.is_ok(), "{report}");
    start_outcome(checked())
        .await
        .expect("a section the App reads in App::config_rule is its own");

    let provided = || {
        App::new()
            .config(runtime_with(&valid))
            .provide_with(|config| Ok(Limit(config.config::<PluginOwned>()?.limit)))
    };
    let report = provided().check_config();
    assert!(report.is_ok(), "{report}");
    let running = provided()
        .start()
        .await
        .expect("a section the App reads in provide_with is its own");
    assert_eq!(running.require_state::<Limit>().expect("provided").0, 1);
    running.shutdown().await.expect("app shutdown");
}

/// `uses_config` 一行认领 plugin 的 section：合法时两边通过，取值不合法时预检与 start 报同一条带调用位置的错误。
#[tokio::test]
async fn uses_config_claims_and_validates_the_section() {
    let valid = strict_with_limit();
    let using = || {
        App::new()
            .config(runtime_with(&valid))
            .uses_config::<PluginOwned>()
    };
    let report = using().check_config();
    assert!(report.is_ok(), "{report}");
    start_outcome(using())
        .await
        .expect("a section declared with uses_config is the App's own");

    let invalid = [("plugin_owned.limit", json!("many"))];
    let broken = || {
        App::new()
            .config(runtime_with(&invalid))
            .uses_config::<PluginOwned>()
    };
    let report = broken().check_config();
    let names = |error: &String| {
        error.contains("App::uses_config at") && error.contains("plugin_owned.limit")
    };
    assert!(report.errors.iter().any(names), "{report}");
    let started = start_outcome(broken()).await.unwrap_err();
    assert!(names(&started), "{started}");
}

/// 注册后两边按同一 schema 校验；只声明不注册时预检按声明校验，start 在启动 plugin 之前失败。
#[tokio::test]
async fn a_registered_or_declared_owner_checks_the_section() {
    let invalid = [("plugin_owned.limit", json!("many"))];
    let registered = || {
        App::new()
            .config(runtime_with(&invalid))
            .plugin(OwnerPlugin)
    };
    let report = registered().check_config();
    let names_key = |error: &String| error.contains("plugin_owned.limit");
    assert!(report.errors.iter().any(names_key), "{report}");
    let started = start_outcome(registered()).await.unwrap_err();
    assert!(started.contains("plugin_owned.limit"), "{started}");

    let valid = strict_with_limit();
    let declared = || {
        App::new()
            .config(runtime_with(&valid))
            .declare_plugin::<OwnerPlugin>()
    };
    let report = declared().check_config();
    assert!(report.is_ok(), "{report}");
    let started = start_outcome(declared()).await.unwrap_err();
    assert!(
        started.contains("App::declare_plugin declared"),
        "{started}"
    );
    start_outcome(declared().plugin(OwnerPlugin))
        .await
        .expect("a declared plugin that is registered starts");
}
