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
