use super::tests::{noop_ws, tcp};
use crate::App;
use kxed_core::ConfigLoader;

pub(super) fn runtime_with(overrides: &[(&str, serde_json::Value)]) -> ConfigLoader {
    let mut loader = ConfigLoader::testing();
    let base = [
        ("fabric.cluster.bind", serde_json::json!("127.0.0.1:0")),
        ("fabric.gossip.bind", serde_json::json!("127.0.0.1:0")),
        ("server.http.bind", serde_json::json!("127.0.0.1:0")),
        ("tasks.storage.url", serde_json::json!("sqlite::memory:")),
    ];
    for (path, value) in base.iter().chain(overrides) {
        loader = loader.with_override(path, value).expect("override");
    }
    loader
}

/// 预检与 start 对同一份配置给出同一结论：公网绑定缺 SecurityPlugin、strict 下拼错的 namespace 都失败。
#[tokio::test]
async fn the_config_check_rejects_what_start_rejects() {
    let public = vec![("server.http.bind", serde_json::json!("0.0.0.0:0"))];
    let unclaimed = vec![
        ("server.http.bind", serde_json::json!("127.0.0.1:0")),
        ("servr.http.bind", serde_json::json!("127.0.0.1:1")),
    ];
    for (overrides, expected) in [
        (public, "without SecurityPlugin"),
        (unclaimed, "no ConfigSection: servr"),
    ] {
        let report = App::new().config(runtime_with(&overrides)).check_config();
        assert!(
            report.errors.iter().any(|error| error.contains(expected)),
            "{report}"
        );
        let started = App::new().config(runtime_with(&overrides)).start();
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
            let metrics = kxed_core::http::get(|| async { "user metrics" });
            App::new().http_router(kxed_core::http::Router::new().route("/metrics", metrics))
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
        (
            "TcpService::with_max_frame_len of App::tcp(\"game\")",
            || App::new().tcp("game", tcp().with_max_frame_len(0)),
        ),
    ];
    for (expected, app) in cases {
        let report = app().config(runtime_with(&[])).check_config();
        assert!(
            report.errors.iter().any(|error| error.contains(expected)),
            "{expected}: {report}"
        );
        let started = app().config(runtime_with(&[])).start();
        let message = started.await.err().expect("start fails").to_string();
        assert!(message.contains(expected), "{expected}: {message}");
    }
}

pub(super) async fn start_outcome(app: App) -> Result<(), String> {
    let running = app.start().await.map_err(|error| error.to_string())?;
    running.shutdown().await.map_err(|error| error.to_string())
}

fn clustered(acknowledged: &[&str]) -> ConfigLoader {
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

/// 带 seeds 启动的进程选中未豁免的进程内 Task 存储时，预检与 `start` 给出同一条拒绝错误；显式豁免后两者均放行。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_config_check_refuses_unacknowledged_process_local_task_storage() {
    let expected = "task_storage: this process starts as part of a cluster";
    let report = App::new().config(clustered(&[])).check_config();
    assert!(
        report.errors.iter().any(|error| error.contains(expected)),
        "{report}"
    );
    let error = start_outcome(App::new().config(clustered(&[])))
        .await
        .unwrap_err();
    assert!(error.contains(expected), "{error}");

    let report = App::new()
        .config(clustered(&["task_storage"]))
        .check_config();
    assert!(report.is_ok(), "{report}");
    let started = start_outcome(App::new().config(clustered(&["task_storage"]))).await;
    assert!(started.is_ok(), "{started:?}");
}

#[test]
fn the_config_check_accepts_what_start_accepts() {
    let lenient = [
        ("server.http.bind", serde_json::json!("127.0.0.1:0")),
        ("servr.http.bind", serde_json::json!("127.0.0.1:1")),
        ("config.strict", serde_json::json!(false)),
    ];
    let report = App::new().config(runtime_with(&lenient)).check_config();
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
        .config(runtime_with(&acknowledged))
        .check_config();
    assert!(report.is_ok(), "{report}");
}

/// `App::http_bind` 覆盖配置地址，预检按覆盖后的地址判定。
#[test]
fn the_config_check_judges_the_app_bind_override() {
    let loopback = [("server.http.bind", serde_json::json!("127.0.0.1:0"))];
    let report = App::new()
        .config(runtime_with(&loopback))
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
        .config(runtime_with(&public))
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
        .config(runtime_with(&declared))
        .plugin(SecurityPlugin::new())
        .check_config();
    assert!(report.is_ok(), "{report}");
    // 经 `App::plugins` 注册的 SecurityPlugin 同样计入，与 start 一致。
    let mut registry = crate::plugin::PluginRegistry::new();
    registry.register(SecurityPlugin::new());
    let report = App::new()
        .config(runtime_with(&declared))
        .plugins(registry)
        .check_config();
    assert!(report.is_ok(), "{report}");
    // 只声明的 SecurityPlugin 与认领 section 一样按已注册判定：同样要求 trusted_proxy，声明后通过。
    let declared_only = |overrides: &[(&str, serde_json::Value)]| {
        App::new()
            .config(runtime_with(overrides))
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
            .config(clustered(acknowledged))
            .plugin(SecurityPlugin::new())
    };
    let report = app(&["task_storage"]).check_config();
    assert!(
        report.errors.iter().any(|error| error.contains(expected)),
        "{report}"
    );
    let error = start_outcome(app(&["task_storage"])).await.unwrap_err();
    assert!(error.contains(expected), "{error}");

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
            .config(runtime_with(&overrides))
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

/// 非法的日志过滤器在预检里报出，与 `run` 安装日志时的失败是同一条；解析在安装之前，不会留下全局 subscriber。
#[tokio::test]
async fn the_config_check_rejects_the_log_filter_that_run_rejects() {
    let app = || {
        App::new()
            .config(runtime_with(&[]))
            .logging(crate::logging::Logging::new().filter("kxed=["))
    };
    let report = app().check_config();
    let rejected = report
        .errors
        .iter()
        .find(|error| error.starts_with("log filter is invalid"))
        .unwrap_or_else(|| panic!("{report}"))
        .clone();
    let message = app().run().await.expect_err("run fails").to_string();
    assert_eq!(message, rejected);
}

/// 独立私网监听模式下，启用 `MeshPlugin`（配置 `mesh.bind`）不依赖主 HTTP 代理策略，预检不发出 `trusted_proxy` 提示。
#[cfg(feature = "mesh")]
#[test]
fn the_config_check_emits_no_trusted_proxy_hint_for_standalone_mesh_bind() {
    use crate::plugins::mesh::MeshPlugin;
    let overrides = [
        ("mesh.enabled", serde_json::json!(true)),
        ("mesh.bind", serde_json::json!("127.0.0.1:0")),
        (
            "mesh.psk",
            serde_json::json!("0123456789abcdef0123456789abcdef"),
        ),
    ];
    let report = App::new()
        .config(runtime_with(&overrides))
        .plugin(MeshPlugin::new())
        .check_config();
    assert!(report.is_ok(), "{report}");
    assert!(
        !report
            .hints
            .iter()
            .any(|hint| hint.contains("trusted_proxy")),
        "standalone mesh.bind must not emit legacy trusted_proxy hint: {:?}",
        report.hints
    );
}
