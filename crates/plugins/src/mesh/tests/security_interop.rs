use crate::mesh::config::MeshConfig;
use crate::mesh::plugin::MeshPlugin;
use crate::mesh::protocol::MESH_SUBPROTOCOL;
use crate::mesh::transport::dial_outbound;
use crate::security::{SecurityMetrics, SecurityPlugin, SecurityRejectReason};
use axum::body::Body;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::ConnectInfo;
use axum::http::header::ORIGIN;
use axum::http::{HeaderValue, Request, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::plugin::{
    Plugin, PluginDeclaration, PluginManager, PluginResult, PluginRun, PublicHttpGraphs,
    SealedHttpPipeline,
};
use kxed_core::{ConfigLoader, ProcessTopology, SecretString, WsRoutes};
use serde_json::{json, Value};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Error as WsError;
use tower::ServiceExt;

const PSK: &str = "0123456789abcdef0123456789abcdef";

struct SealPipeline(Arc<Mutex<Option<SealedHttpPipeline>>>);

impl Plugin for SealPipeline {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<SecurityPlugin>();
        dependencies.require::<MeshPlugin>();
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        *self.0.lock().unwrap() = Some(ctx.seal_http_pipeline()?);
        Ok(())
    }
}

async fn upgrade(ws: WebSocketUpgrade) -> axum::response::Response {
    ws.on_upgrade(|socket| async move {
        drop(socket);
    })
}

async fn upgrade_mesh(ws: WebSocketUpgrade) -> axum::response::Response {
    ws.protocols([MESH_SUBPROTOCOL])
        .on_upgrade(|socket| async move {
            drop(socket);
        })
}

fn ws_upgrade_request(raw_path: &str, peer: IpAddr) -> Request<Body> {
    let mut req = Request::builder()
        .uri(raw_path)
        .header("connection", "Upgrade")
        .header("upgrade", "websocket")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::from((peer, 40_000))));
    req
}

async fn boot_same_port(
    mesh_cfg: MeshConfig,
    overrides: &[(&str, Value)],
) -> (PluginManager, Router) {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone()).unwrap();
    }
    let repo = loader.load().unwrap();
    let pipeline = Arc::new(Mutex::new(None));
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repo).unwrap();
    manager
        .provide_framework_state(ProcessTopology::single_process())
        .unwrap();
    manager
        .provide_framework_state(WsRoutes::default())
        .unwrap();
    manager
        .register(SealPipeline(Arc::clone(&pipeline)))
        .unwrap();
    manager.register(SecurityPlugin::new()).unwrap();
    manager
        .register(MeshPlugin::new().with_config(mesh_cfg))
        .unwrap();
    manager.boot().await.unwrap();

    let sealed = pipeline.lock().unwrap().take().unwrap();
    let router = Router::new()
        .route("/_mesh/v1", get(upgrade_mesh))
        .route("/ws", get(upgrade))
        .fallback(get(upgrade));
    let (router, _) = sealed
        .apply(PublicHttpGraphs::new(router, None))
        .into_parts();
    (manager, router)
}

#[tokio::test]
async fn same_port_mesh_handshake_succeeds_while_browser_ws_and_bypass_attempts_are_rejected() {
    let mesh_cfg = MeshConfig {
        enabled: true,
        psk: Some(SecretString::from(PSK.to_owned())),
        ..MeshConfig::default()
    };
    let (mut manager, router) = boot_same_port(mesh_cfg, &[]).await;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let serve_router = router.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            serve_router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });

    // 1. 真实 Mesh 拨号（无 Origin 头）在默认 enforce_websocket_origin = true 下握手成功。
    let mesh_url = format!("ws://{addr}/_mesh/v1");
    let (_reader, mut writer) = dial_outbound(&mesh_url, Duration::from_secs(5), None)
        .await
        .expect("mesh outbound dial without Origin must succeed on same port");
    writer.close().await;

    // 2. 同端口普通浏览器 WS（/ws）无 Origin 被 403 拒绝；同源 Origin 正常 101 放行。
    let browser_no_origin = format!("ws://{addr}/ws").into_client_request().unwrap();
    match connect_async(browser_no_origin).await {
        Err(WsError::Http(resp)) => assert_eq!(resp.status(), StatusCode::FORBIDDEN),
        other => panic!("expected 403 for /ws without Origin, got {other:?}"),
    }
    let mut browser_same_origin = format!("ws://{addr}/ws").into_client_request().unwrap();
    browser_same_origin.headers_mut().insert(
        ORIGIN,
        HeaderValue::from_str(&format!("http://{addr}")).unwrap(),
    );
    let (socket, resp) = connect_async(browser_same_origin).await.unwrap();
    assert_eq!(resp.status(), StatusCode::SWITCHING_PROTOCOLS);
    drop(socket);

    // 3. 路径穿越、百分号编码、尾斜杠与前缀混淆均不得绕过 CSWSH 守卫。
    let adversarial = [
        "/_mesh/v1/../ws",
        "/%5fmesh/v1",
        "/%5Fmesh/v1",
        "/_mesh%2fv1",
        "/_mesh/v1/",
        "/_mesh/v1_evil",
        "/_mesh/v1/extra",
        "/_mesh//v1",
        "/_mesh/./v1",
    ];
    let peer: IpAddr = "127.0.0.1".parse().unwrap();
    for raw_path in adversarial {
        let resp = router
            .clone()
            .oneshot(ws_upgrade_request(raw_path, peer))
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::FORBIDDEN,
            "adversarial path `{raw_path}` must be rejected with 403"
        );
    }

    let metrics = manager.app_state().get::<SecurityMetrics>().unwrap();
    assert_eq!(
        metrics.reject_total(SecurityRejectReason::WebsocketOrigin),
        1 + adversarial.len() as u64
    );

    server.abort();
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn mesh_allow_ips_honors_trusted_proxy_and_ignores_spoofed_headers_from_untrusted_peers() {
    let mesh_cfg = MeshConfig {
        enabled: true,
        psk: Some(SecretString::from(PSK.to_owned())),
        allow_ips: vec!["203.0.113.0/24".to_owned()],
        ..MeshConfig::default()
    };
    let (mut manager, router) = boot_same_port(
        mesh_cfg.clone(),
        &[
            ("security.trusted_proxy.policy", json!("forwarded_headers")),
            ("security.trusted_proxy.cidrs", json!(["127.0.0.1/32"])),
        ],
    )
    .await;

    let nginx: IpAddr = "127.0.0.1".parse().unwrap();
    let attacker: IpAddr = "198.51.100.99".parse().unwrap();

    // 可信 Nginx 转发白名单内 X-Forwarded-For / X-Real-IP -> 放行（oneshot 无底层升级流，axum 返回非 403）。
    let mut via_xff = ws_upgrade_request("/_mesh/v1", nginx);
    via_xff
        .headers_mut()
        .insert("x-forwarded-for", HeaderValue::from_static("203.0.113.10"));
    let resp = router.clone().oneshot(via_xff).await.unwrap();
    assert_ne!(resp.status(), StatusCode::FORBIDDEN);

    let mut via_real_ip = ws_upgrade_request("/_mesh/v1", nginx);
    via_real_ip
        .headers_mut()
        .insert("x-real-ip", HeaderValue::from_static("203.0.113.11"));
    let resp = router.clone().oneshot(via_real_ip).await.unwrap();
    assert_ne!(resp.status(), StatusCode::FORBIDDEN);

    // 可信 Nginx 转发非白名单客户端 IP -> 403。
    let mut blocked_client = ws_upgrade_request("/_mesh/v1", nginx);
    blocked_client
        .headers_mut()
        .insert("x-forwarded-for", HeaderValue::from_static("198.51.100.5"));
    let resp = router.clone().oneshot(blocked_client).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // 不可信对端伪造 X-Forwarded-For 或 X-Real-IP -> 绝不采信，403 拒绝。
    for (hdr, val) in [
        ("x-forwarded-for", "203.0.113.10"),
        ("x-real-ip", "203.0.113.10"),
    ] {
        let mut spoofed = ws_upgrade_request("/_mesh/v1", attacker);
        spoofed
            .headers_mut()
            .insert(hdr, HeaderValue::from_static(val));
        let resp = router.clone().oneshot(spoofed).await.unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::FORBIDDEN,
            "spoofed `{hdr}` from untrusted peer must be rejected"
        );
    }
    manager.shutdown().await.unwrap();

    // 直连策略（policy = "peer"）下伪造 XFF 拒绝，双栈 IPv4-mapped IPv6 白名单地址放行。
    let (mut direct_mgr, direct_router) = boot_same_port(
        mesh_cfg,
        &[("security.trusted_proxy.policy", json!("peer"))],
    )
    .await;
    let mut spoofed_direct = ws_upgrade_request("/_mesh/v1", attacker);
    spoofed_direct
        .headers_mut()
        .insert("x-forwarded-for", HeaderValue::from_static("203.0.113.10"));
    assert_eq!(
        direct_router
            .clone()
            .oneshot(spoofed_direct)
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );

    let mapped_v6: IpAddr = "::ffff:203.0.113.10".parse().unwrap();
    let resp = direct_router
        .oneshot(ws_upgrade_request("/_mesh/v1", mapped_v6))
        .await
        .unwrap();
    assert_ne!(resp.status(), StatusCode::FORBIDDEN);
    direct_mgr.shutdown().await.unwrap();
}

#[tokio::test]
async fn disabled_mesh_plugin_does_not_exempt_mesh_path_from_websocket_origin() {
    let (mut manager, router) = boot_same_port(MeshConfig::default(), &[]).await;
    let peer: IpAddr = "127.0.0.1".parse().unwrap();
    let resp = router
        .oneshot(ws_upgrade_request("/_mesh/v1", peer))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    manager.shutdown().await.unwrap();
}
