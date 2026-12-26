use crate::mesh::config::{DEFAULT_MAX_FRAME_BYTES, MeshConfig};
use crate::mesh::plugin::{MeshBoundAddr, MeshPlugin};
use crate::mesh::protocol::MESH_SUBPROTOCOL;
use crate::mesh::transport::dial_outbound;
use crate::security::{SecurityMetrics, SecurityPlugin, SecurityRejectReason};
use kxed_core::http::extract::ConnectInfo;
use kxed_core::http::header::{HOST, ORIGIN};
use kxed_core::http::ws::WsUpgrade;
use kxed_core::http::{Body, HeaderValue, Request, Router, StatusCode, get};
use kxed_core::plugin::{
    Plugin, PluginDeclaration, PluginManager, PluginResult, PluginRun, PublicHttpGraphs,
    SealedHttpPipeline,
};
use kxed_core::{ConfigLoader, ProcessTopology, SecretString, WsRoutes};
use kxed_runtime::http_drive::testing::serve_http1_with_ws as serve_router;
use serde_json::Value;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Error as WsError;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const PSK: &str = "0123456789abcdef0123456789abcdef";

struct SealSecurityPipeline(Arc<Mutex<Option<SealedHttpPipeline>>>);

impl Plugin for SealSecurityPipeline {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<SecurityPlugin>();
        dependencies.require::<MeshPlugin>();
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        *self.0.lock().unwrap() = Some(ctx.seal_http_pipeline()?);
        Ok(())
    }
}

async fn upgrade(ws: WsUpgrade) -> kxed_core::http::Response {
    ws.on_upgrade(|socket| async move {
        let _ = socket.close().await;
    })
}

async fn upgrade_mesh(ws: WsUpgrade) -> kxed_core::http::Response {
    ws.protocols([MESH_SUBPROTOCOL])
        .on_upgrade(|socket| async move {
            let _ = socket.close().await;
        })
}

fn ws_upgrade_request(
    raw_path: &str,
    peer: IpAddr,
    host: &str,
    origin: Option<&str>,
) -> Request<Body> {
    let mut builder = Request::builder()
        .uri(raw_path)
        .header(HOST, host)
        .header("connection", "Upgrade")
        .header("upgrade", "websocket")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==");
    if let Some(origin) = origin {
        builder = builder.header(ORIGIN, origin);
    }
    let mut req = builder.body(Body::empty()).unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::from((peer, 40_000))));
    req
}

async fn boot_with_security(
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
        .register(SealSecurityPipeline(Arc::clone(&pipeline)))
        .unwrap();
    manager.register(SecurityPlugin::new()).unwrap();
    manager
        .register(MeshPlugin::new().with_config(mesh_cfg))
        .unwrap();
    manager.boot().await.unwrap();

    let sealed = pipeline.lock().unwrap().take().unwrap();
    let router = Router::new()
        .route("/_mesh/v1", get(upgrade_mesh))
        .route("/ws", get(upgrade));
    let (router, _) = sealed
        .apply(PublicHttpGraphs::new(router, None))
        .into_parts();
    (manager, router)
}

#[tokio::test]
async fn standalone_mesh_bind_does_not_exempt_main_http_from_cswsh_origin_guard() {
    let mesh_cfg = MeshConfig {
        enabled: true,
        bind: Some("127.0.0.1:0".to_owned()),
        psk: Some(SecretString::from(PSK.to_owned())),
        ..MeshConfig::default()
    };
    let (mut manager, router) = boot_with_security(mesh_cfg, &[]).await;

    // 1. 独立私网 mesh.bind 端口正常工作：无 Origin 头的 Mesh 拨号直接握手成功。
    let mesh_addr = manager
        .app_state()
        .get::<MeshBoundAddr>()
        .expect("standalone mesh.bind must publish MeshBoundAddr")
        .0;
    let standalone_url = format!("ws://{mesh_addr}/_mesh/v1");
    let (_reader, mut writer) = dial_outbound(
        &standalone_url,
        Duration::from_secs(5),
        DEFAULT_MAX_FRAME_BYTES,
        None,
    )
    .await
    .expect("mesh outbound dial to standalone mesh.bind must succeed without Origin");
    writer.close().await;

    // 2. 启动主 HTTP 端口（挂载 SecurityPlugin），即使业务路由恰好存在 `/_mesh/v1`，也不再豁免 CSWSH 守卫。
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http_addr = listener.local_addr().unwrap();
    let app = router.clone();
    let server = tokio::spawn(async move {
        let _ = serve_router(listener, app).await;
    });

    // 无 Origin 的 `/_mesh/v1` 与 `/ws` 升级均被主 HTTP 端口 CSWSH 守卫 403 拒绝。
    for path in ["/_mesh/v1", "/ws"] {
        let req = format!("ws://{http_addr}{path}")
            .into_client_request()
            .unwrap();
        match connect_async(req).await {
            Err(WsError::Http(resp)) => assert_eq!(
                resp.status(),
                StatusCode::FORBIDDEN,
                "main HTTP {path} without Origin must be rejected with 403"
            ),
            other => panic!("expected 403 for main HTTP {path} without Origin, got {other:?}"),
        }
    }

    // 跨源 Origin 访问主 HTTP `/_mesh/v1` 同样被 403 拒绝。
    let peer: IpAddr = "127.0.0.1".parse().unwrap();
    let cross_origin = router
        .call_oneshot(ws_upgrade_request(
            "/_mesh/v1",
            peer,
            &http_addr.to_string(),
            Some("https://evil.example"),
        ))
        .await;
    assert_eq!(cross_origin.status(), StatusCode::FORBIDDEN);

    // 同源 Origin 对照：正常放行 101，证明上述 403 确实由 CSWSH 守卫拦截。
    let mut same_origin = format!("ws://{http_addr}/ws")
        .into_client_request()
        .unwrap();
    same_origin.headers_mut().insert(
        ORIGIN,
        HeaderValue::from_str(&format!("http://{http_addr}")).unwrap(),
    );
    let (socket, resp) = connect_async(same_origin).await.unwrap();
    assert_eq!(resp.status(), StatusCode::SWITCHING_PROTOCOLS);
    drop(socket);

    let metrics = manager.app_state().get::<SecurityMetrics>().unwrap();
    assert_eq!(
        metrics.reject_total(SecurityRejectReason::WebsocketOrigin),
        3
    );

    server.abort();
    manager.shutdown().await.unwrap();
}

#[cfg(feature = "auth")]
mod auth_interop;
