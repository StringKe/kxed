//! 覆盖独立 HTTP 监听的单独请求体上限：2 MiB 通过 / 2 MiB+1 返回 413、主口 512 KiB 不变、未指定沿用现行行为与配置覆写。

use crate::support::post_raw;
use kxed::http::HttpListenerService;
use kxed::plugins::rpc::jsonrpc::{JsonRpcPlugin, JsonRpcRouter, JsonRpcStrictSingleOptions};
use kxed::prelude::*;
use serde_json::{Value, json};
use std::net::{Ipv4Addr, SocketAddr};

const KIB_512: usize = 512 * 1024;
const MIB_2: usize = 2 * 1024 * 1024;

fn padded_rpc_body(method: &str, exact_len: usize) -> String {
    let mut body = json!({
        "jsonrpc": "2.0",
        "id": "limit-check",
        "method": method,
        "params": {}
    })
    .to_string();
    assert!(body.len() <= exact_len);
    body.push_str(&" ".repeat(exact_len - body.len()));
    assert_eq!(body.len(), exact_len);
    body
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dedicated_listener_allows_2mib_while_main_port_keeps_512kib_limit() {
    let main_rpc = JsonRpcPlugin::new()
        .with_path("/jsonrpc")
        .with_method_handler("player.ping", |_call| async move {
            Ok(json!({ "from": "main" }))
        });
    let rtp_service = JsonRpcRouter::new()
        .with_path("/rpc")
        .with_strict_single(JsonRpcStrictSingleOptions::new())
        .with_max_body_bytes(MIB_2)
        .with_method_handler("rtp.status", |_call| async move {
            Ok(json!({ "from": "dedicated" }))
        })
        .into_listener_service()
        .expect("build dedicated service")
        .with_bind_addr(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .with_loopback_only(true);

    let loader = kxed::config::ConfigLoader::testing()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.http.max_body_bytes", KIB_512)
        .unwrap();

    let running = App::new()
        .without_logging()
        .config(loader)
        .plugin(main_rpc)
        .http_listener("rtp_internal", rtp_service)
        .start()
        .await
        .expect("start app with separate body limits");

    let main_addr = running.http_addr();
    let rtp_addr = running
        .http_listener_addr("rtp_internal")
        .expect("rtp_internal addr");
    let json_headers = [("Content-Type", "application/json")];

    // 独立 listener：恰好 2 MiB 通过，2 MiB + 1 字节返回 413。
    let body_2mib = padded_rpc_body("rtp.status", MIB_2);
    let (status_2mib, resp_2mib) = post_raw(rtp_addr, "/rpc", &json_headers, &body_2mib).await;
    assert_eq!(status_2mib, 200, "{resp_2mib}");
    let parsed: Value = serde_json::from_str(&resp_2mib).unwrap();
    assert_eq!(parsed["result"]["from"], "dedicated");

    let body_2mib_plus_1 = format!("{body_2mib} ");
    let (status_over, _) = post_raw(rtp_addr, "/rpc", &json_headers, &body_2mib_plus_1).await;
    assert_eq!(status_over, 413);

    // 主口：保持 server.http.max_body_bytes = 512 KiB 不变（512 KiB 通过，512 KiB + 1 返回 413）。
    let body_512k = padded_rpc_body("player.ping", KIB_512);
    let (main_ok_status, main_ok_body) =
        post_raw(main_addr, "/jsonrpc", &json_headers, &body_512k).await;
    assert_eq!(main_ok_status, 200, "{main_ok_body}");
    let main_parsed: Value = serde_json::from_str(&main_ok_body).unwrap();
    assert_eq!(main_parsed["result"]["from"], "main");

    let body_512k_plus_1 = format!("{body_512k} ");
    let (main_over_status, _) =
        post_raw(main_addr, "/jsonrpc", &json_headers, &body_512k_plus_1).await;
    assert_eq!(main_over_status, 413);

    running.shutdown().await.expect("shutdown ok");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn jsonrpc_plugin_loopback_listener_propagates_explicit_body_limit_without_raising_main() {
    let rtp_plugin = JsonRpcPlugin::new()
        .with_path("/rpc")
        .with_procedure_fallback(false)
        .with_strict_single(JsonRpcStrictSingleOptions::new())
        .with_max_body_bytes(MIB_2)
        .with_loopback_listener("rtp_plugin", SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .with_method_handler(
            "rtp.status",
            |_call| async move { Ok(json!({ "ok": true })) },
        );

    let loader = kxed::config::ConfigLoader::testing()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.http.max_body_bytes", KIB_512)
        .unwrap();

    let running = App::new()
        .without_logging()
        .config(loader)
        .routes(|router| {
            router.route(
                "/main-echo",
                kxed::http::post(|body: kxed::bytes::Bytes| async move { body.len().to_string() }),
            );
        })
        .plugin(rtp_plugin)
        .start()
        .await
        .expect("start app with jsonrpc plugin loopback listener");

    let main_addr = running.http_addr();
    let rtp_addr = running
        .http_listener_addr("rtp_plugin")
        .expect("rtp_plugin addr");
    let json_headers = [("Content-Type", "application/json")];

    let body_2mib = padded_rpc_body("rtp.status", MIB_2);
    let (ok_2mib, _) = post_raw(rtp_addr, "/rpc", &json_headers, &body_2mib).await;
    assert_eq!(ok_2mib, 200);
    let (over_2mib, _) = post_raw(rtp_addr, "/rpc", &json_headers, &format!("{body_2mib} ")).await;
    assert_eq!(over_2mib, 413);

    let main_512k = "a".repeat(KIB_512);
    let (main_ok, main_len) = post_raw(main_addr, "/main-echo", &[], &main_512k).await;
    assert_eq!(main_ok, 200);
    assert_eq!(main_len, KIB_512.to_string());
    let (main_over, _) = post_raw(main_addr, "/main-echo", &[], &format!("{main_512k}a")).await;
    assert_eq!(main_over, 413);

    running.shutdown().await.expect("shutdown ok");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dedicated_listener_defaults_to_global_limit_and_honors_config_override() {
    // 未指定 max_body_bytes 时沿用全局 server.http.max_body_bytes（512 KiB）。
    let default_rpc = JsonRpcPlugin::new()
        .with_path("/default-rpc")
        .with_procedure_fallback(false)
        .with_loopback_listener("default_rpc", SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .with_method_handler("rpc.ping", |_call| async move {
            Ok(json!({ "listener": "default" }))
        });

    // 通过 server.http.listeners.configured_rpc.max_body_bytes 单独覆盖为 2 MiB。
    let configured_router = JsonRpcRouter::new()
        .with_path("/cfg-rpc")
        .with_max_body_bytes(MIB_2)
        .with_method_handler("rpc.ping", |_call| async move {
            Ok(json!({ "listener": "configured" }))
        })
        .into_router()
        .unwrap();
    let configured_service = HttpListenerService::new(configured_router).with_loopback_only(true);

    let loader = kxed::config::ConfigLoader::testing()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.http.max_body_bytes", KIB_512)
        .unwrap()
        .with_override("server.http.listeners.configured_rpc.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.http.listeners.configured_rpc.max_body_bytes", MIB_2)
        .unwrap();

    let running = App::new()
        .without_logging()
        .config(loader)
        .plugin(default_rpc)
        .http_listener("configured_rpc", configured_service)
        .start()
        .await
        .expect("start app with default and config-overridden listeners");

    let default_addr = running
        .http_listener_addr("default_rpc")
        .expect("default_rpc addr");
    let configured_addr = running
        .http_listener_addr("configured_rpc")
        .expect("configured_rpc addr");
    let json_headers = [("Content-Type", "application/json")];

    let body_512k = padded_rpc_body("rpc.ping", KIB_512);
    let (ok_512k, _) = post_raw(default_addr, "/default-rpc", &json_headers, &body_512k).await;
    assert_eq!(ok_512k, 200);
    let (over_512k, _) = post_raw(
        default_addr,
        "/default-rpc",
        &json_headers,
        &format!("{body_512k} "),
    )
    .await;
    assert_eq!(over_512k, 413);

    let body_2mib = padded_rpc_body("rpc.ping", MIB_2);
    let (ok_2mib, resp_2mib) =
        post_raw(configured_addr, "/cfg-rpc", &json_headers, &body_2mib).await;
    assert_eq!(ok_2mib, 200, "{resp_2mib}");
    let (over_2mib, _) = post_raw(
        configured_addr,
        "/cfg-rpc",
        &json_headers,
        &format!("{body_2mib} "),
    )
    .await;
    assert_eq!(over_2mib, 413);

    running.shutdown().await.expect("shutdown ok");
}
