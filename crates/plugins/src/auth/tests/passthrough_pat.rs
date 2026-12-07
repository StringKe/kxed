use crate::auth::{
    AlwaysValidSession, AuthConfig, AuthError, AuthGuard, AuthGuards, AuthPlugin, TokenScope,
};
use axum::body::Body;
use axum::http::header::AUTHORIZATION;
#[cfg(feature = "auth-session")]
use axum::http::Method;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::routing::get;
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::access::{AccessError, Grants, GuardAccess, GuardAccessRegistry};
use kxed_core::plugin::{
    AppState, Plugin, PluginDeclaration, PluginResult, PluginRun, PublicHttpGraphs,
    SealedHttpPipeline,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigSection, ExposeSecret, Identity, RequestContext};
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;

type PipelineSlot = Arc<Mutex<Option<SealedHttpPipeline>>>;

struct CapturePipeline(PipelineSlot);

impl Plugin for CapturePipeline {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<AuthPlugin>();
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        *self.0.lock().unwrap() = Some(ctx.seal_http_pipeline()?);
        Ok(())
    }
}

fn apply_pipeline(slot: &PipelineSlot, router: Router) -> Router {
    slot.lock()
        .unwrap()
        .take()
        .unwrap()
        .apply(PublicHttpGraphs::new(router, None))
        .into_parts()
        .0
}

async fn echo_auth(headers: HeaderMap, context: RequestContext) -> String {
    let auth = headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("none");
    let who = context.identity().map_or_else(
        || "anon".to_owned(),
        |id| format!("{}:{}", id.guard(), id.subject()),
    );
    format!("{who}|{auth}")
}

fn make_request(path: &str, auth_header: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().uri(path);
    if let Some(value) = auth_header {
        builder = builder.header(AUTHORIZATION, value);
    }
    let mut request = builder.body(Body::empty()).unwrap();
    request
        .extensions_mut()
        .insert(RequestContext::new("test", AppState::default()));
    request
}

async fn send(router: &Router, request: Request<Body>) -> (StatusCode, String) {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

#[tokio::test]
async fn passthrough_preserves_third_party_bearer_while_anonymous_still_rejects_invalid_bearer() {
    let pipeline = PipelineSlot::default();
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("auth.anonymous_paths", json!(["/public"]))
        .config_override("auth.passthrough_paths", json!(["/webhook"]))
        .plugin(AuthPlugin::new())
        .plugin(CapturePipeline(pipeline.clone()))
        .boot()
        .await
        .unwrap();
    let router = apply_pipeline(
        &pipeline,
        Router::new()
            .route("/webhook/stripe", get(echo_auth))
            .route("/public", get(echo_auth))
            .route("/private", get(echo_auth)),
    );

    // 透传路径：携带任意第三方 Bearer（含超长或含空格），原样到达 handler 且身份为匿名。
    let (status, body) = send(
        &router,
        make_request("/webhook/stripe", Some("Bearer third-party-secret-key")),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "anon|Bearer third-party-secret-key");

    // 匿名路径（可选认证）：不带凭据放行，但带无效 Bearer 仍返回 401（零安全回归）。
    assert_eq!(
        send(&router, make_request("/public", None)).await,
        (StatusCode::OK, "anon|none".to_owned())
    );
    assert_eq!(
        send(
            &router,
            make_request("/public", Some("Bearer invalid-token"))
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );

    // 百分号编码伪装不可绕过 passthrough。
    assert_eq!(
        send(
            &router,
            make_request("/%77ebhook/stripe", Some("Bearer third-party-secret-key")),
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );

    running.shutdown().await.unwrap();
}

#[test]
fn passthrough_paths_validate_disjointness_and_percent_encoding_immunity() {
    use crate::proptest_support::run_cases;

    // 交集冲突 fail-closed。
    let mut dup_anon = AuthConfig::defaults();
    dup_anon["anonymous_paths"] = json!(["/hook"]);
    dup_anon["passthrough_paths"] = json!(["/hook"]);
    let config: AuthConfig = serde_json::from_value(dup_anon).unwrap();
    assert!(config.validate().is_err());

    let mut dup_req = AuthConfig::defaults();
    dup_req["required_paths"] = json!(["/hook"]);
    dup_req["passthrough_paths"] = json!(["/hook"]);
    let config: AuthConfig = serde_json::from_value(dup_req).unwrap();
    assert!(config.validate().is_err());

    // Property test：任意 passthrough 前缀的单字节百分号编码伪装均不得命中透传。
    run_cases(128, 0x51a7_c0de, |rng, seed| {
        let seg = rng.ident(2, 8);
        let suffix = rng.ident(1, 6);
        let prefix = format!("/{seg}");
        let mut value = AuthConfig::defaults();
        value["default_policy"] = json!("required");
        value["passthrough_paths"] = json!([prefix]);
        let config: AuthConfig = serde_json::from_value(value).unwrap();
        assert!(config.validate().is_ok(), "seed={seed}");

        let clean = format!("/{seg}/{suffix}");
        assert_eq!(
            config.requires_identity(&clean, &[]),
            Some(false),
            "seed={seed}"
        );

        let idx = rng.usize(seg.len());
        let byte = seg.as_bytes()[idx];
        let disguised = format!("/{}%{:02x}{}/{suffix}", &seg[..idx], byte, &seg[idx + 1..]);
        assert_eq!(
            config.requires_identity(&disguised, &[]),
            Some(true),
            "seed={seed} disguised={disguised}"
        );
    });
}

struct StaticGrants;

impl GuardAccess for StaticGrants {
    async fn grants(&self, _identity: &Identity) -> Result<Grants, AccessError> {
        Ok(Grants::new(["admin"], ["orders.read", "orders.write", "billing.refund"]).unwrap())
    }
}

#[tokio::test]
async fn personal_access_token_guard_enforces_abilities_and_revocation() {
    let pipeline = PipelineSlot::default();
    let pat_guard = AuthGuard::personal_access_token("pat")
        .unwrap()
        .with_access(StaticGrants);
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override(
            "auth.guard_paths",
            json!([{ "prefix": "/api", "guard": "pat" }]),
        )
        .plugin(
            AuthPlugin::new()
                .with_backend(AlwaysValidSession)
                .with_pat_guard(pat_guard),
        )
        .plugin(CapturePipeline(pipeline.clone()))
        .boot()
        .await
        .unwrap();

    let guards = running.state::<AuthGuards>().unwrap();
    let pat = guards.pat("pat").expect("pat guard registered");

    // 拒绝空名称或零 TTL。
    assert!(matches!(
        pat.issue("svc-1", "   ", ["orders.read"], None).await,
        Err(AuthError::Invalid)
    ));
    assert!(matches!(
        pat.issue("svc-1", "ci", ["orders.read"], Some(Duration::ZERO))
            .await,
        Err(AuthError::Invalid)
    ));

    let issued = pat
        .issue(
            "svc-1",
            "ci-bot",
            ["orders.read"],
            Some(Duration::from_secs(3600)),
        )
        .await
        .unwrap();
    assert_eq!(pat.list("svc-1").await.unwrap().len(), 1);

    // 经 AuthLayer 校验成功并注入 pat 身份。
    let router = apply_pipeline(
        &pipeline,
        Router::new().route("/api/orders", get(echo_auth)),
    );
    let bearer = format!("Bearer {}", issued.token.expose_secret());
    let (status, body) = send(&router, make_request("/api/orders", Some(&bearer))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.starts_with("pat:svc-1|"), "body={body}");

    // 权限收窄单调性：只授予 orders.read，不含 orders.write 且剥离 admin 角色。
    let sessions = guards.get("pat").unwrap();
    let identity = sessions
        .authenticate_token(issued.token.expose_secret())
        .await
        .unwrap();
    assert_eq!(
        guards.token_scope(&identity).await.unwrap(),
        TokenScope::Abilities(vec!["orders.read".to_owned()])
    );
    let access = running.state::<GuardAccessRegistry>().unwrap();
    let grants = access.grants(&identity).await.unwrap();
    assert!(grants.has_permission("orders.read"));
    assert!(!grants.has_permission("orders.write"));
    assert!(!grants.has_role("admin"));

    // 撤销后立即 401。
    assert!(pat.revoke("svc-1", &issued.session.id).await.unwrap());
    assert_eq!(
        send(&router, make_request("/api/orders", Some(&bearer)))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );

    running.shutdown().await.unwrap();
}

#[cfg(feature = "auth-session")]
#[tokio::test]
async fn pat_guard_rejects_cookie_sessions_in_check_config() {
    let invalid = AuthGuard::personal_access_token("pat")
        .unwrap()
        .with_sessions();
    let result = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .plugin(crate::session::SessionPlugin::new())
        .plugin(AuthPlugin::new().with_pat_guard(invalid))
        .boot()
        .await;
    let err = match result {
        Ok(_) => panic!("PAT guard with_sessions must fail"),
        Err(err) => err.to_string(),
    };
    assert!(err.contains("does not allow Cookie sessions"), "err={err}");
    let _ = Method::GET;
}
