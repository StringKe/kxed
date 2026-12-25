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
    use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
    ws.accept_response(&derive_accept_key(ws.sec_websocket_key().as_bytes()))
}

async fn upgrade_mesh(ws: WsUpgrade) -> kxed_core::http::Response {
    use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
    let ws = ws.protocols([MESH_SUBPROTOCOL]);
    ws.accept_response(&derive_accept_key(ws.sec_websocket_key().as_bytes()))
}

async fn serve_router(listener: TcpListener, router: Router) {
    use kxed_core::http::{Method, header, to_bytes};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let service = router.into_service();
    while let Ok((mut stream, peer)) = listener.accept().await {
        let service = service.clone();
        tokio::spawn(async move {
            let (mut buf, mut tmp) = (Vec::with_capacity(4096), [0u8; 4096]);
            let end = loop {
                if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break p;
                }
                let Ok(n) = stream.read(&mut tmp).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                buf.extend_from_slice(&tmp[..n]);
            };
            let Ok(head) = std::str::from_utf8(&buf[..end]) else {
                return;
            };
            let mut lines = head.split("\r\n");
            let mut parts = lines.next().unwrap_or("").split_whitespace();
            let (Some(m), Some(target)) = (parts.next(), parts.next()) else {
                return;
            };
            let Ok(method) = Method::from_bytes(m.as_bytes()) else {
                return;
            };
            let is_head = method == Method::HEAD;
            let (mut builder, mut content_len, mut chunked) =
                (Request::builder().method(method).uri(target), 0usize, false);
            for (k, v) in lines.filter_map(|l| l.split_once(':')) {
                let (k, v) = (k.trim(), v.trim());
                if k.eq_ignore_ascii_case("content-length") {
                    content_len = v.parse().unwrap_or(0);
                } else if k.eq_ignore_ascii_case("transfer-encoding")
                    && v.to_ascii_lowercase().contains("chunked")
                {
                    chunked = true;
                }
                builder = builder.header(k, v);
            }
            let mut rest = buf[end + 4..].to_vec();
            let body = if chunked {
                let mut decoded = Vec::new();
                loop {
                    let le = loop {
                        if let Some(p) = rest.windows(2).position(|w| w == b"\r\n") {
                            break p;
                        }
                        match stream.read(&mut tmp).await {
                            Ok(n) if n > 0 => rest.extend_from_slice(&tmp[..n]),
                            _ => return,
                        }
                    };
                    let Ok(s) = std::str::from_utf8(&rest[..le]) else {
                        return;
                    };
                    let Ok(sz) =
                        usize::from_str_radix(s.split(';').next().unwrap_or("").trim(), 16)
                    else {
                        return;
                    };
                    rest.drain(..le + 2);
                    if sz == 0 {
                        break;
                    }
                    while rest.len() < sz + 2 {
                        match stream.read(&mut tmp).await {
                            Ok(n) if n > 0 => rest.extend_from_slice(&tmp[..n]),
                            _ => return,
                        }
                    }
                    decoded.extend_from_slice(&rest[..sz]);
                    rest.drain(..sz + 2);
                }
                decoded
            } else {
                while rest.len() < content_len {
                    match stream.read(&mut tmp).await {
                        Ok(n) if n > 0 => rest.extend_from_slice(&tmp[..n]),
                        _ => break,
                    }
                }
                rest.truncate(content_len);
                rest
            };
            let Ok(mut req) = builder.body(Body::from(body)) else {
                return;
            };
            req.extensions_mut().insert(ConnectInfo(peer));
            let res = service.call(req).await;
            let status = res.status();
            let mut out = format!(
                "HTTP/1.1 {} {}\r\n",
                status.as_u16(),
                status.canonical_reason().unwrap_or("")
            )
            .into_bytes();
            if status == StatusCode::SWITCHING_PROTOCOLS {
                for (k, v) in res.headers() {
                    out.extend_from_slice(format!("{}: ", k.as_str()).as_bytes());
                    out.extend_from_slice(v.as_bytes());
                    out.extend_from_slice(b"\r\n");
                }
                out.extend_from_slice(b"\r\n");
                let _ = stream.write_all(&out).await;
                let _ = stream.flush().await;
                let mut drain = [0u8; 256];
                while matches!(stream.read(&mut drain).await, Ok(n) if n > 0) {}
                return;
            }
            let headers = res.headers().clone();
            let body_bytes = to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap_or_default();
            let mut has_len = false;
            for (k, v) in &headers {
                if k == header::TRANSFER_ENCODING || k == header::CONNECTION {
                    continue;
                }
                has_len |= k == header::CONTENT_LENGTH;
                out.extend_from_slice(format!("{}: ", k.as_str()).as_bytes());
                out.extend_from_slice(v.as_bytes());
                out.extend_from_slice(b"\r\n");
            }
            if !has_len && status != StatusCode::NO_CONTENT && status != StatusCode::NOT_MODIFIED {
                out.extend_from_slice(
                    format!("content-length: {}\r\n", body_bytes.len()).as_bytes(),
                );
            }
            out.extend_from_slice(b"connection: close\r\n\r\n");
            if !is_head {
                out.extend_from_slice(&body_bytes);
            }
            let _ = stream.write_all(&out).await;
            let _ = stream.shutdown().await;
        });
    }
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
        serve_router(listener, app).await;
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
mod auth_interop {
    use super::*;
    use crate::auth::AuthPlugin;
    use crate::auth::jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use kxed_core::RequestContext;
    use kxed_core::http::Response;
    use kxed_core::http::header::AUTHORIZATION;
    use kxed_core::http::middleware::Next;
    use kxed_core::plugin::AppState;
    use serde::Serialize;
    use serde_json::json;

    const JWT_KEY: &[u8; 64] = b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    struct SealSecurityAndAuthPipeline(Arc<Mutex<Option<SealedHttpPipeline>>>);

    impl Plugin for SealSecurityAndAuthPipeline {
        fn declare(&self, dependencies: &mut PluginDeclaration) {
            dependencies.require::<SecurityPlugin>();
            dependencies.require::<AuthPlugin>();
            dependencies.require::<MeshPlugin>();
        }

        async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
            *self.0.lock().unwrap() = Some(ctx.seal_http_pipeline()?);
            Ok(())
        }
    }

    #[derive(Serialize)]
    struct Claims<'a> {
        sub: &'a str,
        iss: &'a str,
        aud: &'a str,
        exp: u64,
    }

    async fn attach_request_context(mut request: Request, next: Next) -> Response {
        request
            .extensions_mut()
            .insert(RequestContext::new("req-interop", AppState::default()));
        next.run(request).await
    }

    fn issue_token() -> String {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let mut header = Header::new(Algorithm::HS256);
        header.kid = Some("main".to_owned());
        header.typ = Some("JWT".to_owned());
        encode(
            &header,
            &Claims {
                sub: "user-1",
                iss: "https://issuer.example",
                aud: "kxed-api",
                exp: now + 600,
            },
            &EncodingKey::from_secret(JWT_KEY).unwrap(),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn standalone_mesh_bind_does_not_exempt_main_http_from_auth_guard() {
        let repo = ConfigLoader::testing()
            .with_override("audit.actor_id_type", "varchar")
            .unwrap()
            .with_override("auth.default_policy", "required")
            .unwrap()
            .with_override("auth.anonymous_paths", json!([]))
            .unwrap()
            .with_override(
                "auth.jwt",
                json!({
                    "enabled": true,
                    "issuers": ["https://issuer.example"],
                    "audiences": ["kxed-api"],
                    "clock_skew": "30s",
                    "reject_expiring_in_less_than": "0s",
                    "require_expiration": true,
                    "validate_not_before": true,
                    "require_not_before": false,
                    "require_type": true,
                    "keys": [{
                        "kid": "main",
                        "algorithm": "HS256",
                        "material": {
                            "format": "hmac_base64",
                            "value": STANDARD.encode(JWT_KEY)
                        }
                    }]
                }),
            )
            .unwrap()
            .load()
            .unwrap();

        let mesh_cfg = MeshConfig {
            enabled: true,
            bind: Some("127.0.0.1:0".to_owned()),
            psk: Some(SecretString::from(PSK.to_owned())),
            ..MeshConfig::default()
        };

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
            .register(SealSecurityAndAuthPipeline(Arc::clone(&pipeline)))
            .unwrap();
        manager.register(SecurityPlugin::new()).unwrap();
        manager.register(AuthPlugin::new()).unwrap();
        manager
            .register(MeshPlugin::new().with_config(mesh_cfg))
            .unwrap();
        manager.boot().await.unwrap();

        // 独立私网 Mesh 端口不受主 HTTP Auth 守卫阻拦。
        let mesh_addr = manager
            .app_state()
            .get::<MeshBoundAddr>()
            .expect("standalone mesh.bind must publish MeshBoundAddr")
            .0;
        let (_reader, mut writer) = dial_outbound(
            &format!("ws://{mesh_addr}/_mesh/v1"),
            Duration::from_secs(5),
            DEFAULT_MAX_FRAME_BYTES,
            None,
        )
        .await
        .expect("standalone mesh listener accepts dial without HTTP bearer token");
        writer.close().await;

        let sealed = pipeline.lock().unwrap().take().unwrap();
        let router = Router::new().route("/_mesh/v1", get(|| async { "ok" }));
        let (router, _) = sealed
            .apply(PublicHttpGraphs::new(router, None))
            .into_parts();
        let router = router.layer(kxed_core::http::middleware::from_fn(attach_request_context));

        let peer: IpAddr = "127.0.0.1".parse().unwrap();

        // 主 HTTP 端口 `/_mesh/v1` 无凭证请求必须被 Auth 守卫以 401 拒绝（不再自动加入 AnonymousPaths）。
        let mut unauth_get = Request::builder()
            .uri("/_mesh/v1")
            .header(HOST, "127.0.0.1:8080")
            .body(Body::empty())
            .unwrap();
        unauth_get
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from((peer, 40_000))));
        let resp = router.call_oneshot(unauth_get).await;
        assert_eq!(
            resp.status(),
            StatusCode::UNAUTHORIZED,
            "main HTTP GET /_mesh/v1 without credentials must be rejected with 401"
        );

        // 带同源 Origin 的 WS 升级请求通过 CSWSH 后，同样被 Auth 守卫以 401 拒绝。
        let unauth_ws = ws_upgrade_request(
            "/_mesh/v1",
            peer,
            "127.0.0.1:8080",
            Some("http://127.0.0.1:8080"),
        );
        let resp = router.call_oneshot(unauth_ws).await;
        assert_eq!(
            resp.status(),
            StatusCode::UNAUTHORIZED,
            "main HTTP same-origin WS /_mesh/v1 without credentials must be rejected with 401"
        );

        // 对照：携带合法 Bearer JWT 时放行 200 OK。
        let mut authed_get = Request::builder()
            .uri("/_mesh/v1")
            .header(HOST, "127.0.0.1:8080")
            .header(AUTHORIZATION, format!("Bearer {}", issue_token()))
            .body(Body::empty())
            .unwrap();
        authed_get
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from((peer, 40_000))));
        let resp = router.call_oneshot(authed_get).await;
        assert_eq!(resp.status(), StatusCode::OK);

        manager.shutdown().await.unwrap();
    }
}
