use super::super::config::SHOW;
use super::show::the_row;
use super::{call, json_of};
use crate::app::config_check_tests::runtime_with;
use crate::protocol::Ws;
use crate::runtime::RuntimeConfig;
use crate::{App, AppErr};
use kxed_core::command::{Output, ParsedArgs};
use kxed_core::ConfigLoader;
use serde_json::json;
use std::net::{SocketAddr, TcpListener};
use std::time::Duration;

fn addr(text: &str) -> SocketAddr {
    text.parse().expect("socket addr")
}

/// 正常路径：App 单值 Builder 覆盖高于配置来源，在 `config show` 与 `config show --all` 均可见且在文本 note 中标明来源。
#[tokio::test]
async fn app_builder_overrides_outrank_config_sources_and_appear_in_config_show() {
    let loader = runtime_with(&[
        ("server.http.bind", json!("127.0.0.1:8080")),
        ("server.websocket.bind", json!("127.0.0.1:8081")),
        ("server.management.bind", json!("127.0.0.1:8082")),
        ("server.udp.idle_timeout", json!("15s")),
        ("tasks.concurrency", json!(4)),
    ]);
    let make_app = || {
        App::new()
            .config(loader.clone())
            .http_bind(addr("127.0.0.1:9000"))
            .ws_bind(addr("127.0.0.1:9001"))
            .management_bind(addr("127.0.0.1:9002"))
            .task_concurrency(16)
            .udp_idle_timeout(Duration::from_secs(45))
    };

    for all in [false, true] {
        let mut args = ParsedArgs::new();
        if all {
            args.set_flag("all");
        }
        let outcome = call(&SHOW, make_app(), args).await;
        assert_eq!(outcome.code, 0);
        let Output::Table(table) = &outcome.output else {
            panic!("table output expected");
        };
        assert_eq!(table.notes().len(), 1, "{:?}", table.notes());
        let note = &table.notes()[0];
        for expected in [
            "server.http.bind (App::http_bind)",
            "server.websocket.bind (App::ws_bind)",
            "server.management.bind (App::management_bind)",
            "server.udp.idle_timeout (App::udp_idle_timeout)",
            "tasks.concurrency (App::task_concurrency)",
        ] {
            assert!(note.contains(expected), "missing {expected} in {note}");
        }

        let rows = outcome.output.to_json();
        assert_eq!(
            the_row(&rows, "server.http.bind")["value"],
            "127.0.0.1:9000"
        );
        assert_eq!(
            the_row(&rows, "server.websocket.bind")["value"],
            "127.0.0.1:9001"
        );
        assert_eq!(
            the_row(&rows, "server.management.bind")["value"],
            "127.0.0.1:9002"
        );
        assert_eq!(the_row(&rows, "server.udp.idle_timeout")["value"], "45s");
        assert_eq!(the_row(&rows, "tasks.concurrency")["value"], "16");
    }
}

/// 反例：未设 Builder 覆盖时仍显示配置值且无 note；裸 `show` 与前缀过滤只展示对应键，且不破坏敏感键脱敏。
#[tokio::test]
async fn config_show_keeps_plain_sources_bare_show_and_redaction_without_spurious_notes() {
    let loader = runtime_with(&[
        ("server.http.bind", json!("127.0.0.1:8080")),
        ("tasks.concurrency", json!(6)),
        (
            "show_outer.inner.material",
            json!("sentinel-builder-secret"),
        ),
    ]);
    let outcome = call(&SHOW, App::new().config(loader.clone()), ParsedArgs::new()).await;
    assert_eq!(outcome.code, 0);
    let Output::Table(table) = &outcome.output else {
        panic!("table output expected");
    };
    assert!(table.notes().is_empty(), "{:?}", table.notes());
    let rows = outcome.output.to_json();
    assert_eq!(
        the_row(&rows, "server.http.bind")["value"],
        "127.0.0.1:8080"
    );
    assert_eq!(the_row(&rows, "tasks.concurrency")["value"], "6");
    assert_eq!(
        the_row(&rows, "show_outer.inner.material")["value"],
        "<redacted>"
    );
    assert!(!rows.to_string().contains("sentinel-builder-secret"));

    // 裸 `show` 仅设置了 `.http_bind(...)` 时只展示该键，不带出 `server` 下的未配置默认值。
    let bare = App::new()
        .config(ConfigLoader::testing())
        .http_bind(addr("127.0.0.1:9100"))
        .task_concurrency(8);
    let bare_rows = json_of(&SHOW, bare, ParsedArgs::new()).await;
    assert_eq!(
        bare_rows,
        json!([
            { "key": "server.http.bind", "value": "127.0.0.1:9100" },
            { "key": "tasks.concurrency", "value": "8" },
        ])
    );

    // 前缀过滤只报告命中的 Builder 覆盖。
    let mut filtered = ParsedArgs::new();
    filtered.push("namespace", "tasks.concurrency");
    let scoped = call(
        &SHOW,
        App::new()
            .config(loader)
            .http_bind(addr("127.0.0.1:9100"))
            .task_concurrency(12),
        filtered,
    )
    .await;
    let Output::Table(table) = &scoped.output else {
        panic!("table output expected");
    };
    assert_eq!(table.notes().len(), 1, "{:?}", table.notes());
    assert!(table.notes()[0].contains("tasks.concurrency (App::task_concurrency)"));
    assert!(!table.notes()[0].contains("server.http.bind"));
}

/// 以真实 `App::start()` 绑定地址与 `apply_overrides` 生效值为基准，逐项核对 `config show` 文本与 `--json` 输出。
#[tokio::test]
async fn config_show_matches_real_app_startup_bindings_and_effective_overrides() {
    let reservations = [(); 3].map(|()| TcpListener::bind("127.0.0.1:0").expect("reserve port"));
    let [http, ws, management] = reservations
        .each_ref()
        .map(|listener| listener.local_addr().expect("listener address"));
    let loader = runtime_with(&[
        ("server.http.bind", json!("127.0.0.1:8080")),
        ("server.websocket.bind", json!("127.0.0.1:8081")),
        ("server.management.bind", json!("127.0.0.1:8082")),
        ("server.udp.idle_timeout", json!("15s")),
        ("tasks.concurrency", json!(64)),
    ]);
    let build_app = || {
        App::new()
            .config(loader.clone())
            .http_bind(http)
            .ws_bind(ws)
            .management_bind(management)
            .task_concurrency(96)
            .udp_idle_timeout(Duration::from_secs(42))
            .routes(|router| {
                router.ws("/live", |_: Ws| async { Ok::<(), AppErr>(()) });
            })
    };

    // 1. 真实启动 App 拿到最终监听地址，并经同一条 `apply_overrides` 链路拿到最终任务并发与 UDP 空闲超时。
    let override_probe = build_app();
    let parts = RuntimeConfig::from_repository(loader.clone().load().expect("load"))
        .expect("runtime config")
        .into_parts();
    let mut task = parts.task;
    let mut transport = parts.server.limits;
    override_probe
        .apply_overrides(&mut task, &mut transport)
        .expect("apply_overrides");

    drop(reservations);
    let running = build_app().start().await.expect("start app");
    let live_http = running.http_addr();
    let live_ws = running.ws_addr().expect("separate ws listener");
    let live_mgmt = running.management_addr().expect("management listener");
    running.shutdown().await.expect("shutdown app");

    // 2. 对比 `config show` 普通文本输出（含 `note:`）与 `--json` 输出（保持 `[{\"key\",\"value\"}]`）。
    let text_outcome = call(&SHOW, build_app(), ParsedArgs::new()).await;
    assert_eq!(text_outcome.code, 0);
    let Output::Table(table) = &text_outcome.output else {
        panic!("table output expected");
    };
    assert_eq!(table.columns(), ["key", "value"]);
    assert_eq!(table.notes().len(), 1, "{:?}", table.notes());
    let rendered_note = format!("note: {}", table.notes()[0]);
    assert!(rendered_note.contains("server.http.bind (App::http_bind)"));
    assert!(rendered_note.contains("server.websocket.bind (App::ws_bind)"));
    assert!(rendered_note.contains("server.management.bind (App::management_bind)"));
    assert!(rendered_note.contains("tasks.concurrency (App::task_concurrency)"));
    assert!(rendered_note.contains("server.udp.idle_timeout (App::udp_idle_timeout)"));

    let mut json_args = ParsedArgs::new();
    json_args.set_flag("json");
    let json_rows = json_of(&SHOW, build_app(), json_args).await;
    assert_eq!(json_rows, text_outcome.output.to_json());
    assert_eq!(
        the_row(&json_rows, "server.http.bind")["value"],
        live_http.to_string()
    );
    assert_eq!(
        the_row(&json_rows, "server.websocket.bind")["value"],
        live_ws.to_string()
    );
    assert_eq!(
        the_row(&json_rows, "server.management.bind")["value"],
        live_mgmt.to_string()
    );
    assert_eq!(
        the_row(&json_rows, "tasks.concurrency")["value"],
        task.concurrency.to_string()
    );
    assert_eq!(
        the_row(&json_rows, "server.udp.idle_timeout")["value"],
        kxed_duration::format_duration(transport.udp_idle_timeout).to_string()
    );
}
