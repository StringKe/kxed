//! 覆盖 `public_enabled = false` 与 `server.role = worker` 下的显式内部回环监听绑定、隔离与停机排空顺序。

use crate::support::{build_rtp_service, get_raw, post_raw, OrderRecorder, SharedStateTag};
use kxed::http::HttpListenerService;
use kxed::plugins::rpc::jsonrpc::{JsonRpcPlugin, JsonRpcRouter};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use serde_json::{json, Value};
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

const MIB_2: usize = 2 * 1024 * 1024;
const KIB_512: usize = 512 * 1024;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn worker_role_binds_explicit_loopback_listener_without_public_http_and_drains_in_order() {
    // 故意先占用一个端口填给 server.http.bind，证明 worker 角色下完全不绑定公网主口。
    let occupied = TcpListener::bind("127.0.0.1:0").expect("occupy public port");
    let occupied_addr = occupied.local_addr().unwrap();

    let auth_calls = Arc::new(AtomicUsize::new(0));
    let events = Arc::new(Mutex::new(Vec::new()));
    let slow_entered = Arc::new(Notify::new());
    let slow_release = Arc::new(Notify::new());

    let worker_only_service = build_rtp_service(
        Arc::clone(&auth_calls),
        Arc::clone(&events),
        Arc::clone(&slow_entered),
        Arc::clone(&slow_release),
    )
    .with_worker_only();

    let allow_public_off_plugin = JsonRpcPlugin::new()
        .with_path("/worker-rpc")
        .with_procedure_fallback(false)
        .with_max_body_bytes(MIB_2)
        .with_loopback_listener(
            "worker_internal",
            SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
        )
        .with_allow_when_public_disabled(true)
        .with_method_handler("worker.ping", |_call| async move {
            Ok(json!({ "role": "worker" }))
        });

    // 未显式开启的普通独立监听：在 worker（public_enabled = false）下必须保持跳过。
    let default_skipped = HttpListenerService::new(
        JsonRpcRouter::new()
            .with_path("/skipped")
            .into_router()
            .unwrap(),
    )
    .with_bind_addr(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
    .with_loopback_only(true);

    let loader = kxed::config::ConfigLoader::testing()
        .with_override("server.role", "worker")
        .unwrap()
        .with_override("server.http.bind", occupied_addr.to_string())
        .unwrap()
        .with_override("server.http.max_body_bytes", KIB_512)
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.shutdown.drain_delay", "0s")
        .unwrap();

    let running = App::new()
        .without_logging()
        .config(loader)
        .provide(SharedStateTag("worker-core"))
        .plugin(OrderRecorder {
            events: Arc::clone(&events),
        })
        .plugin(allow_public_off_plugin)
        .http_listener("rtp_worker", worker_only_service)
        .http_listener("default_skipped", default_skipped)
        .start()
        .await
        .expect("worker role starts with explicit loopback listeners");

    let mgmt_addr = running.management_addr().expect("management addr");
    let rtp_addr = running
        .http_listener_addr("rtp_worker")
        .expect("worker_only listener must bind in worker role");
    let internal_addr = running
        .http_listener_addr("worker_internal")
        .expect("allow_when_public_disabled listener must bind in worker role");
    assert!(
        running.http_listener_addr("default_skipped").is_none(),
        "default listener must be skipped when public_enabled = false"
    );

    // 1. 管理端口就绪，内部监听隔离运维路径。
    let (ready_status, _) = get_raw(mgmt_addr, "/readyz").await;
    assert_eq!(ready_status, 200);
    for probe in ["/healthz", "/readyz", "/metrics"] {
        let (status, _) = get_raw(rtp_addr, probe).await;
        assert_eq!(status, 404, "worker listener must isolate {probe}");
    }

    // 2. 独立回环监听可正常服务，并遵守单独的 2 MiB 请求体上限。
    let mut big_body =
        r#"{"jsonrpc":"2.0","id":"w1","method":"worker.ping","params":{}}"#.to_owned();
    big_body.push_str(&" ".repeat(MIB_2 - big_body.len()));
    let (ok_status, ok_body) = post_raw(
        internal_addr,
        "/worker-rpc",
        &[("Content-Type", "application/json")],
        &big_body,
    )
    .await;
    assert_eq!(ok_status, 200, "{ok_body}");
    let ok_json: Value = serde_json::from_str(&ok_body).unwrap();
    assert_eq!(ok_json["result"]["role"], "worker");

    let (over_status, _) = post_raw(
        internal_addr,
        "/worker-rpc",
        &[("Content-Type", "application/json")],
        &format!("{big_body} "),
    )
    .await;
    assert_eq!(over_status, 413);

    // 3. 停机排空顺序：先停接受新连接并排空在途请求，随后才执行下游插件 shutdown。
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
            r#"{"jsonrpc":"2.0","id":"slow-w1","method":"rtp.slow","params":{}}"#,
        )
        .await
    });
    tokio::time::timeout(EVENT_LIMIT, entered)
        .await
        .expect("worker in-flight request entered");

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
    .expect("worker loopback listener stops accepting during drain");

    slow_release.notify_one();
    let (slow_status, slow_body) = tokio::time::timeout(EVENT_LIMIT, in_flight)
        .await
        .expect("worker in-flight request finishes")
        .unwrap();
    assert_eq!(slow_status, 200, "{slow_body}");

    tokio::time::timeout(EVENT_LIMIT, shutdown)
        .await
        .expect("worker shutdown finishes")
        .unwrap()
        .expect("worker shutdown ok");

    assert_eq!(
        *events.lock().unwrap(),
        vec!["dedicated_request_finished", "plugin_shutdown"]
    );
    assert!(tokio::net::TcpStream::connect(rtp_addr).await.is_err());
    assert!(tokio::net::TcpStream::connect(internal_addr).await.is_err());
    drop(occupied);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn public_disabled_and_web_role_respect_bind_policy_boundaries() {
    let make_router = || {
        JsonRpcRouter::new()
            .with_path("/rpc")
            .with_method_handler("ping", |_call| async move { Ok(json!({ "ok": true })) })
            .into_router()
            .unwrap()
    };

    // 1. server.public.enabled = false（role = all）：仅 AllowWhenPublicDisabled 绑定；PublicEnabled 与 WorkerOnly 跳过。
    let loader = kxed::config::ConfigLoader::testing()
        .with_override("server.public.enabled", false)
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap();

    let running = App::new()
        .without_logging()
        .config(loader)
        .http_listener(
            "allow_public_off",
            HttpListenerService::new(make_router())
                .with_bind_addr(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
                .with_loopback_only(true)
                .with_allow_when_public_disabled(true),
        )
        .http_listener(
            "worker_only",
            HttpListenerService::new(make_router())
                .with_bind_addr(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
                .with_worker_only(),
        )
        .http_listener(
            "default_public",
            HttpListenerService::new(make_router())
                .with_bind_addr(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
                .with_loopback_only(true),
        )
        .start()
        .await
        .expect("start app with public.enabled = false");

    let addr = running
        .http_listener_addr("allow_public_off")
        .expect("allow_public_off must bind when public.enabled = false");
    assert!(running.http_listener_addr("worker_only").is_none());
    assert!(running.http_listener_addr("default_public").is_none());

    let (status, _) = post_raw(
        addr,
        "/rpc",
        &[("Content-Type", "application/json")],
        r#"{"jsonrpc":"2.0","id":"1","method":"ping","params":{}}"#,
    )
    .await;
    assert_eq!(status, 200);
    running.shutdown().await.expect("shutdown ok");

    // 2. server.role = web：WorkerOnly 跳过，普通 PublicEnabled 正常绑定。
    let web_loader = kxed::config::ConfigLoader::testing()
        .with_override("server.role", "web")
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap();

    let web_running = App::new()
        .without_logging()
        .config(web_loader)
        .http_listener(
            "worker_only",
            HttpListenerService::new(make_router())
                .with_bind_addr(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
                .with_worker_only(),
        )
        .http_listener(
            "default_public",
            HttpListenerService::new(make_router())
                .with_bind_addr(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
                .with_loopback_only(true),
        )
        .start()
        .await
        .expect("start web app");

    assert!(web_running.http_listener_addr("worker_only").is_none());
    assert!(web_running.http_listener_addr("default_public").is_some());
    web_running.shutdown().await.expect("shutdown web ok");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn invalid_worker_or_body_limit_declarations_fail_both_check_config_and_start() {
    let make_router = || {
        JsonRpcRouter::new()
            .with_path("/rpc")
            .into_router()
            .unwrap()
    };

    // 1. allow_when_public_disabled 未开 loopback_only
    let build_missing_loopback = || {
        let loader = kxed::config::ConfigLoader::testing()
            .with_override("server.role", "worker")
            .unwrap()
            .with_override("server.management.bind", "127.0.0.1:0")
            .unwrap();
        App::new().without_logging().config(loader).http_listener(
            "bad_worker",
            HttpListenerService::new(make_router())
                .with_bind_addr(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
                .with_allow_when_public_disabled(true),
        )
    };
    assert!(!build_missing_loopback().check_config().is_ok());
    let err = build_missing_loopback()
        .start()
        .await
        .err()
        .expect("missing loopback_only must fail");
    assert!(
        err.to_string().contains("with_loopback_only(true)"),
        "{err}"
    );

    // 2. worker_only 绑定非回环地址
    let build_non_loopback = || {
        let loader = kxed::config::ConfigLoader::testing()
            .with_override("server.role", "worker")
            .unwrap()
            .with_override("server.management.bind", "127.0.0.1:0")
            .unwrap();
        App::new().without_logging().config(loader).http_listener(
            "bad_non_loopback",
            HttpListenerService::new(make_router())
                .with_bind_addr(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)))
                .with_worker_only(),
        )
    };
    assert!(!build_non_loopback().check_config().is_ok());
    let err = build_non_loopback()
        .start()
        .await
        .err()
        .expect("non-loopback worker listener must fail");
    assert!(err.to_string().contains("loopback"), "{err}");

    // 3. max_body_bytes = 0
    let build_zero_body = || {
        let loader = kxed::config::ConfigLoader::testing()
            .with_override("server.http.bind", "127.0.0.1:0")
            .unwrap();
        App::new().without_logging().config(loader).http_listener(
            "bad_zero",
            HttpListenerService::new(make_router())
                .with_bind_addr(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
                .with_max_body_bytes(0),
        )
    };
    assert!(!build_zero_body().check_config().is_ok());
    let err = build_zero_body()
        .start()
        .await
        .err()
        .expect("zero max_body_bytes must fail");
    assert!(err.to_string().contains("max_body_bytes"), "{err}");
}
