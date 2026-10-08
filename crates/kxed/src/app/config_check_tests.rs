use super::tests::{noop_ws, tcp};
use crate::{App, RuntimeConfig};

pub(super) fn runtime_with(overrides: &[(&str, serde_json::Value)]) -> RuntimeConfig {
    let mut loader = crate::ConfigLoader::testing();
    let base = [
        ("fabric.cluster.bind", serde_json::json!("127.0.0.1:0")),
        ("fabric.gossip.bind", serde_json::json!("127.0.0.1:0")),
        ("server.http.bind", serde_json::json!("127.0.0.1:0")),
        ("tasks.storage.url", serde_json::json!("sqlite::memory:")),
    ];
    for (path, value) in base.iter().chain(overrides) {
        loader = loader.with_override(path, value).expect("override");
    }
    RuntimeConfig::from_repository(loader.load().expect("repository")).expect("runtime config")
}

/// 预检与 start 对同一份配置给出同一结论：公网绑定缺 SecurityPlugin、strict 下的未认领 namespace 都失败；
/// 未认领的处理建议是改键名或登记 section，不是关 strict。
#[tokio::test]
async fn the_config_check_rejects_what_start_rejects() {
    let public = vec![("server.http.bind", serde_json::json!("0.0.0.0:0"))];
    let unclaimed = vec![
        ("server.http.bind", serde_json::json!("127.0.0.1:0")),
        ("servr.http.bind", serde_json::json!("127.0.0.1:1")),
    ];
    let remedy = "servr; fix the key, or register the application's own section with kxed::config_section! (or read it before run())";
    for (overrides, expected) in [(public, "without SecurityPlugin"), (unclaimed, remedy)] {
        let report = App::new()
            .runtime_config(runtime_with(&overrides))
            .check_config();
        assert!(
            report.errors.iter().any(|error| error.contains(expected)),
            "{report}"
        );
        let started = App::new().runtime_config(runtime_with(&overrides)).start();
        let message = started.await.err().expect("start fails").to_string();
        assert!(message.contains(expected), "{expected}: {message}");
    }
}

/// App 登记与路由、监听登记的错误不依赖外部服务，预检与 start 报出同一条。
#[tokio::test]
async fn the_config_check_rejects_the_registration_errors_start_rejects() {
    type Build = fn() -> App;
    let cases: [(&str, Build); 7] = [
        ("/metrics are reserved by kxed", || {
            let metrics = axum::routing::get(|| async { "user metrics" });
            App::new().axum_router(crate::AxumRouter::new().route("/metrics", metrics))
        }),
        ("concurrency must be in 1..=", || {
            App::new().task_concurrency(0)
        }),
        ("udp.idle_timeout must be positive", || {
            App::new().udp_idle_timeout(std::time::Duration::ZERO)
        }),
        ("App::version", || App::new().version("1").version("2")),
        ("duplicate WebSocket route /chat", || {
            App::new().ws("/chat", noop_ws).ws("/chat", noop_ws)
        }),
        ("App::tcp(\"game\") is registered twice", || {
            App::new().tcp("game", tcp()).tcp("game", tcp())
        }),
        ("TcpService::max_frame_len of App::tcp(\"game\")", || {
            App::new().tcp("game", tcp().max_frame_len(0))
        }),
    ];
    for (expected, app) in cases {
        let report = app().runtime_config(runtime_with(&[])).check_config();
        assert!(
            report.errors.iter().any(|error| error.contains(expected)),
            "{expected}: {report}"
        );
        let started = app().runtime_config(runtime_with(&[])).start();
        let message = started.await.err().expect("start fails").to_string();
        assert!(message.contains(expected), "{expected}: {message}");
    }
}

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

kxed_core::config_section!(PluginOwned, plugins = [OwnerPlugin]);

pub(super) async fn start_outcome(app: App) -> Result<(), String> {
    let running = app.start().await.map_err(|error| error.to_string())?;
    running.shutdown().await.map_err(|error| error.to_string())
}

/// 编入了 section 却没注册 owner plugin：`config.strict` 下预检与 start 都以未认领失败；注册后两边都通过。
#[tokio::test]
async fn the_config_check_claims_only_sections_of_registered_plugins() {
    let overrides = [
        ("config.strict", serde_json::json!(true)),
        ("presence.single_connection", serde_json::json!(true)),
        ("plugin_owned.limit", serde_json::json!(1)),
    ];
    let report = App::new()
        .runtime_config(runtime_with(&overrides))
        .check_config();
    assert_eq!(report.unclaimed, ["plugin_owned"], "{report}");
    // 有 schema、只是 owner 没注册：两边都点名 owner 并建议注册，不建议改键名或关 strict。
    let unregistered = "plugin_owned (OwnerPlugin); register the plugin";
    assert!(
        report
            .errors
            .iter()
            .any(|error| error.contains(unregistered) && !error.contains("strict")),
        "{report}"
    );
    let started = start_outcome(App::new().runtime_config(runtime_with(&overrides))).await;
    assert!(started.unwrap_err().contains(unregistered));

    // 预检分支只声明 owner 即认领；正式 App 只声明不注册时 start 在启动 plugin 之前失败。
    let declared = || {
        App::new()
            .runtime_config(runtime_with(&overrides))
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

    // 应用在 run 之前自己读过的 section 两边都算认领，不论 owner 是否注册。
    let read_by_main = runtime_with(&overrides);
    read_by_main.repository().section::<PluginOwned>().unwrap();
    let report = App::new()
        .runtime_config(read_by_main.clone())
        .check_config();
    assert!(report.is_ok(), "{report}");
    start_outcome(App::new().runtime_config(read_by_main))
        .await
        .expect("start accepts a section main already read");

    let registered = || {
        App::new()
            .runtime_config(runtime_with(&overrides))
            .plugin(OwnerPlugin)
    };
    let report = registered().check_config();
    assert!(report.is_ok(), "{report}");
    assert!(report.unclaimed.is_empty(), "{report}");
    start_outcome(registered())
        .await
        .expect("start accepts what the check accepts");
}

fn clustered(acknowledged: &[&str]) -> RuntimeConfig {
    runtime_with(&[
        ("fabric.seeds", serde_json::json!(["127.0.0.1:9"])),
        ("fabric.placement.expected_nodes", serde_json::json!(2)),
        (
            "fabric.allow_process_local",
            serde_json::json!(acknowledged),
        ),
        ("server.http.bind", serde_json::json!("127.0.0.1:0")),
        ("server.public.enabled", serde_json::json!(false)),
    ])
}

/// 带 seeds 启动的进程选中未承认的进程内 Task 存储：预检与 start 同一条错误，承认后预检通过、start 不再因它失败。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_config_check_refuses_unacknowledged_process_local_task_storage() {
    let expected = "task_storage: this process starts as part of a cluster";
    let report = App::new().runtime_config(clustered(&[])).check_config();
    assert!(
        report.errors.iter().any(|error| error.contains(expected)),
        "{report}"
    );
    let started = start_outcome(App::new().runtime_config(clustered(&[]))).await;
    assert!(started.unwrap_err().contains(expected));

    let report = App::new()
        .runtime_config(clustered(&["task_storage"]))
        .check_config();
    assert!(report.is_ok(), "{report}");
    let started = start_outcome(App::new().runtime_config(clustered(&["task_storage"]))).await;
    assert!(started.is_ok(), "{started:?}");
}

#[test]
fn the_config_check_accepts_what_start_accepts() {
    let lenient = [
        ("server.http.bind", serde_json::json!("127.0.0.1:0")),
        ("servr.http.bind", serde_json::json!("127.0.0.1:1")),
        ("config.strict", serde_json::json!(false)),
    ];
    let report = App::new()
        .runtime_config(runtime_with(&lenient))
        .check_config();
    assert!(report.is_ok(), "{report}");
    assert_eq!(report.unclaimed, ["servr"]);
    let acknowledged = [
        ("server.http.bind", serde_json::json!("0.0.0.0:0")),
        (
            "server.http.allow_without_security",
            serde_json::json!(true),
        ),
        ("server.management.bind", serde_json::json!("127.0.0.1:0")),
    ];
    let report = App::new()
        .runtime_config(runtime_with(&acknowledged))
        .check_config();
    assert!(report.is_ok(), "{report}");
}

/// `App::http_bind` 覆盖配置地址，预检按覆盖后的地址判定。
#[test]
fn the_config_check_judges_the_app_bind_override() {
    let loopback = [("server.http.bind", serde_json::json!("127.0.0.1:0"))];
    let report = App::new()
        .runtime_config(runtime_with(&loopback))
        .http_bind("0.0.0.0:0".parse().unwrap())
        .check_config();
    assert!(
        report
            .errors
            .iter()
            .any(|error| error.contains("without SecurityPlugin")),
        "{report}"
    );
}

#[cfg(feature = "security")]
#[test]
fn the_config_check_requires_a_trusted_proxy_policy_for_a_public_security_bind() {
    use crate::plugins::security::SecurityPlugin;
    let public = [
        ("server.http.bind", serde_json::json!("0.0.0.0:0")),
        ("server.management.bind", serde_json::json!("127.0.0.1:0")),
    ];
    let report = App::new()
        .runtime_config(runtime_with(&public))
        .plugin(SecurityPlugin::new())
        .check_config();
    assert!(
        report
            .errors
            .iter()
            .any(|error| error.contains("security.trusted_proxy.policy")),
        "{report}"
    );
    let mut declared = public.to_vec();
    declared.push(("security.trusted_proxy.policy", serde_json::json!("peer")));
    let report = App::new()
        .runtime_config(runtime_with(&declared))
        .plugin(SecurityPlugin::new())
        .check_config();
    assert!(report.is_ok(), "{report}");
    // 经 `App::plugins` 注册的 SecurityPlugin 同样计入，与 start 一致。
    let mut registry = crate::plugin::PluginRegistry::new();
    registry.register(SecurityPlugin::new());
    let report = App::new()
        .runtime_config(runtime_with(&declared))
        .plugins(registry)
        .check_config();
    assert!(report.is_ok(), "{report}");
    // 只声明的 SecurityPlugin 与认领 section 一样按已注册判定：同样要求 trusted_proxy，声明后通过。
    let declared_only = |overrides: &[(&str, serde_json::Value)]| {
        App::new()
            .runtime_config(runtime_with(overrides))
            .declare_plugin::<SecurityPlugin>()
            .check_config()
    };
    let report = declared_only(&public[..]);
    let policy = |error: &String| error.contains("security.trusted_proxy.policy");
    assert!(report.errors.iter().any(policy), "{report}");
    let report = declared_only(&declared[..]);
    assert!(report.is_ok(), "{report}");
}

/// 进程内限流计数在集群里：预检与 start 同一条错误；经 `fabric.allow_process_local` 承认后两边都通过。
#[cfg(feature = "security")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_config_check_refuses_an_unacknowledged_process_local_rate_limit() {
    use crate::plugins::security::SecurityPlugin;
    let expected = "rate_limit: this process starts as part of a cluster";
    let app = |acknowledged: &[&str]| {
        App::new()
            .runtime_config(clustered(acknowledged))
            .plugin(SecurityPlugin::new())
    };
    let report = app(&["task_storage"]).check_config();
    assert!(
        report.errors.iter().any(|error| error.contains(expected)),
        "{report}"
    );
    let started = start_outcome(app(&["task_storage"])).await;
    assert!(started.unwrap_err().contains(expected));

    let acknowledged = ["task_storage", "rate_limit"];
    let report = app(&acknowledged).check_config();
    assert!(report.is_ok(), "{report}");
    let started = start_outcome(app(&acknowledged)).await;
    assert!(started.is_ok(), "{started:?}");
}

/// 不接公开连接的后台进程：`auto` 不建转发器、预检通过；显式 `true` 与 build 同一条 fail-closed。
#[cfg(feature = "livecell")]
#[test]
fn the_config_check_judges_livecell_forward_like_build() {
    use crate::plugins::livecell::LivecellPlugin;
    let check = |forward: &str| {
        let overrides = [
            ("server.public.enabled", serde_json::json!(false)),
            ("livecell.forward.enabled", serde_json::json!(forward)),
        ];
        App::new()
            .runtime_config(runtime_with(&overrides))
            .declare_plugin::<LivecellPlugin>()
            .check_config()
    };
    let forced = check("true");
    assert!(
        forced
            .errors
            .iter()
            .any(|error| error.contains("PUBLIC_CONNECTIONS")),
        "{forced}"
    );
    let auto = check("auto");
    assert!(
        !auto.errors.iter().any(|error| error.contains("livecell")),
        "{auto}"
    );
}
