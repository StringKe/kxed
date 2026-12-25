#![cfg(feature = "rpc-jsonrpc")]

//! 覆盖独立监听的严格 JSON-RPC Router：三面端口隔离、严格单请求解码与鉴权前置、回环限定与顺序优雅停机。

mod body_limits;
mod support;
mod worker_binding;

use kxed::http::HttpListenerService;
use kxed::plugins::rpc::jsonrpc::{JsonRpcPlugin, JsonRpcRouter, JsonRpcStrictSingleOptions};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use serde_json::{Value, json};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use support::{
    OrderRecorder, SharedStateTag, build_rtp_service, detect_non_loopback_ipv4, get_raw, post_raw,
};
use tokio::sync::Notify;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dedicated_strict_jsonrpc_isolates_ports_enforces_strict_rules_and_shuts_down_in_order() {
    let auth_calls = Arc::new(AtomicUsize::new(0));
    let events = Arc::new(Mutex::new(Vec::new()));
    let slow_entered = Arc::new(Notify::new());
    let slow_release = Arc::new(Notify::new());
    let rtp_service = build_rtp_service(
        Arc::clone(&auth_calls),
        Arc::clone(&events),
        Arc::clone(&slow_entered),
        Arc::clone(&slow_release),
    );

    let main_rpc = JsonRpcPlugin::new()
        .with_path("/jsonrpc")
        .with_method_handler("player.ping", |_call| async move {
            Ok(json!({ "pong": "main" }))
        });

    let loader = kxed::config::ConfigLoader::testing()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.shutdown.drain_delay", "0s")
        .unwrap();

    let running = App::new()
        .without_logging()
        .config(loader)
        .provide(SharedStateTag("game-core"))
        .plugin(OrderRecorder {
            events: Arc::clone(&events),
        })
        .plugin(main_rpc)
        .http_listener("rtp_admin", rtp_service)
        .start()
        .await
        .expect("start app with dedicated listener");

    let main_addr = running.http_addr();
    let mgmt_addr = running.management_addr().expect("management addr");
    let rtp_addr = running
        .http_listener_addr("rtp_admin")
        .expect("dedicated listener addr");
    assert!(rtp_addr.ip().is_loopback());
    assert_ne!(main_addr.port(), rtp_addr.port());
    assert_ne!(mgmt_addr.port(), rtp_addr.port());

    // 1. 就绪探针仅在管理端口响应 200，独立端口与主端口均不暴露探针。
    let (ready_status, _) = get_raw(mgmt_addr, "/readyz").await;
    assert_eq!(ready_status, 200);
    for probe in ["/healthz", "/readyz", "/metrics"] {
        let (status, _) = get_raw(rtp_addr, probe).await;
        assert_eq!(status, 404, "dedicated port must isolate {probe}");
    }
    let (mgmt_rpc_status, _) = post_raw(mgmt_addr, "/internal/rtp", &[], "{}").await;
    assert_eq!(mgmt_rpc_status, 404);

    // 2. 主端口与独立端口各自只响应自己的路径与方法。
    let (main_on_rtp_path, _) = post_raw(main_addr, "/internal/rtp", &[], "{}").await;
    assert_eq!(main_on_rtp_path, 404);
    let (rtp_on_main_path, _) = post_raw(rtp_addr, "/jsonrpc", &[], "{}").await;
    assert_eq!(rtp_on_main_path, 404);

    let (status, body) = post_raw(
        main_addr,
        "/jsonrpc",
        &[("Content-Type", "application/json")],
        r#"{"jsonrpc":"2.0","id":"m1","method":"player.ping","params":{}}"#,
    )
    .await;
    assert_eq!(status, 200);
    let main_json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(main_json["result"]["pong"], "main");

    let (status, body) = post_raw(
        main_addr,
        "/jsonrpc",
        &[("Content-Type", "application/json")],
        r#"{"jsonrpc":"2.0","id":"m2","method":"rtp.set","params":{}}"#,
    )
    .await;
    assert_eq!(status, 200);
    let main_miss: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(main_miss["error"]["code"], -32601);

    // 3. 独立端口先鉴权后解析：无 token 发非法 JSON 直接回 401，不触发 JSON 解析错误。
    let (unauth_status, _) = post_raw(
        rtp_addr,
        "/internal/rtp",
        &[("Content-Type", "text/plain")],
        "{not-json",
    )
    .await;
    assert_eq!(unauth_status, 401);
    assert_eq!(auth_calls.load(Ordering::SeqCst), 1);

    // 4. 严格单请求解码 + 自定义协议错误格式：重复字段回 400 + custom_protocol_error。
    let auth_headers = [
        ("Content-Type", "application/json"),
        ("x-internal-token", "secret-rtp-token"),
    ];
    let (dup_status, dup_body) = post_raw(
        rtp_addr,
        "/internal/rtp",
        &auth_headers,
        r#"{"jsonrpc":"2.0","id":"1","method":"rtp.set","method":"rtp.set","params":{}}"#,
    )
    .await;
    assert_eq!(dup_status, 400);
    let dup_json: Value = serde_json::from_str(&dup_body).unwrap();
    assert_eq!(dup_json["custom_protocol_error"], true);
    assert_eq!(dup_json["error"]["code"], -32600);

    // 5. 独立端口正常调用自己方法成功，调用主端口方法返回 -32601。
    let (ok_status, ok_body) = post_raw(
        rtp_addr,
        "/internal/rtp",
        &auth_headers,
        r#"{"jsonrpc":"2.0","id":"req-1","method":"rtp.set","params":{"rtp":9650}}"#,
    )
    .await;
    assert_eq!(ok_status, 200);
    let ok_json: Value = serde_json::from_str(&ok_body).unwrap();
    assert_eq!(ok_json["result"]["ok"], true);
    assert_eq!(ok_json["result"]["caller"], "aggregator");
    assert_eq!(ok_json["result"]["tag"], "game-core");

    let (miss_status, miss_body) = post_raw(
        rtp_addr,
        "/internal/rtp",
        &auth_headers,
        r#"{"jsonrpc":"2.0","id":"req-2","method":"player.ping","params":{}}"#,
    )
    .await;
    assert_eq!(miss_status, 200);
    let miss_json: Value = serde_json::from_str(&miss_body).unwrap();
    assert_eq!(miss_json["error"]["code"], -32601);

    // 6. 绑定回环时外部非回环地址无法连接同一端口。
    if let Some(external_ip) = detect_non_loopback_ipv4() {
        let external = SocketAddr::new(IpAddr::V4(external_ip), rtp_addr.port());
        let connect =
            tokio::time::timeout(EVENT_LIMIT, tokio::net::TcpStream::connect(external)).await;
        assert!(
            matches!(connect, Ok(Err(_)) | Err(_)),
            "loopback dedicated listener must not accept connections on {external}"
        );
    }

    // 7. 停机顺序：先停接受新连接并排空在途独立请求，随后才执行下游插件 shutdown。
    let entered = slow_entered.notified();
    tokio::pin!(entered);
    entered.as_mut().enable();
    let in_flight = tokio::spawn(async move {
        post_raw(
            rtp_addr,
            "/internal/rtp",
            &[
                ("Content-Type", "application/json"),
                ("x-internal-token", "secret-rtp-token"),
            ],
            r#"{"jsonrpc":"2.0","id":"slow-1","method":"rtp.slow","params":{}}"#,
        )
        .await
    });
    tokio::time::timeout(EVENT_LIMIT, entered)
        .await
        .expect("in-flight dedicated request entered");

    let shutdown = tokio::spawn(async move { running.shutdown().await });
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            if tokio::net::TcpStream::connect(rtp_addr).await.is_err() {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("dedicated listener stops accepting connections during drain");

    slow_release.notify_one();
    let (slow_status, slow_body) = tokio::time::timeout(EVENT_LIMIT, in_flight)
        .await
        .expect("in-flight request finishes")
        .unwrap();
    assert_eq!(slow_status, 200);
    let slow_json: Value = serde_json::from_str(&slow_body).unwrap();
    assert_eq!(slow_json["result"]["drained"], true);

    tokio::time::timeout(EVENT_LIMIT, shutdown)
        .await
        .expect("shutdown finishes")
        .unwrap()
        .expect("shutdown ok");

    assert_eq!(
        *events.lock().unwrap(),
        vec!["dedicated_request_finished", "plugin_shutdown"]
    );
    assert!(
        tokio::net::TcpStream::connect(rtp_addr).await.is_err(),
        "dedicated listener socket must be closed after shutdown"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_only_dedicated_listener_rejects_non_loopback_bind_before_start() {
    let service = HttpListenerService::new(
        JsonRpcRouter::new()
            .with_path("/internal/rtp")
            .into_router()
            .unwrap(),
    )
    .with_bind_addr(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)))
    .with_loopback_only(true);

    let err = App::new()
        .without_logging()
        .config(
            kxed::config::ConfigLoader::testing()
                .with_override("server.http.bind", "127.0.0.1:0")
                .unwrap(),
        )
        .http_listener("rtp_admin", service)
        .start()
        .await
        .err()
        .expect("non-loopback bind must be rejected");
    assert!(err.to_string().contains("loopback"), "{err}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn jsonrpc_plugin_with_loopback_listener_does_not_mount_on_main_port() {
    let plugin = JsonRpcPlugin::new()
        .with_path("/admin/rpc")
        .with_procedure_fallback(false)
        .with_strict_single(JsonRpcStrictSingleOptions::new())
        .with_loopback_listener("admin_rpc", SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .with_method_handler("admin.echo", |call| async move { Ok(call.params) });

    let running = App::new()
        .without_logging()
        .config(
            kxed::config::ConfigLoader::testing()
                .with_override("server.http.bind", "127.0.0.1:0")
                .unwrap(),
        )
        .plugin(plugin)
        .start()
        .await
        .expect("start app");

    let main_addr = running.http_addr();
    let admin_addr = running
        .http_listener_addr("admin_rpc")
        .expect("admin_rpc addr");

    let (main_status, _) = post_raw(
        main_addr,
        "/admin/rpc",
        &[("Content-Type", "application/json")],
        r#"{"jsonrpc":"2.0","id":"1","method":"admin.echo","params":{"v":1}}"#,
    )
    .await;
    assert_eq!(main_status, 404);

    let (admin_status, admin_body) = post_raw(
        admin_addr,
        "/admin/rpc",
        &[("Content-Type", "application/json")],
        r#"{"jsonrpc":"2.0","id":"1","method":"admin.echo","params":{"v":1}}"#,
    )
    .await;
    assert_eq!(admin_status, 200);
    let parsed: Value = serde_json::from_str(&admin_body).unwrap();
    assert_eq!(parsed["result"]["v"], 1);

    running.shutdown().await.expect("shutdown ok");
}
