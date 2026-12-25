use super::*;
use crate::debug_bar::access::{DEBUG_HEADER, build_cookie_header};
use crate::debug_bar::gate::{DebugGateLayer, DebugGateState};
use crate::debug_bar::http::router;
use crate::debug_bar::panels::CorePanelsContributor;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use axum::response::Html;
use axum::routing::get;
use axum::{Json, Router};
use http_body_util::BodyExt;
use kxed_core::ConfigLoader;
use kxed_core::debug_trace::{
    TraceColumnSpec, TraceContributor, TraceEntry, TracePanelCategory, TracePanelDescriptor,
    TraceRegistry, record,
};
use kxed_core::plugin::{AppState, Plugin};
use kxed_core::request::RequestContext;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

struct DemoPluginContributor;

impl TraceContributor for DemoPluginContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new("demo", "debug-panel-demo", "Demo")
                .with_category(TracePanelCategory::Custom)
                .with_order(25)
                .with_columns(vec![TraceColumnSpec::new(
                    "summary",
                    "debug-col-summary",
                    "Summary",
                )]),
        ]
    }
}

fn test_config(activation: DebugBarActivation) -> DebugBarConfig {
    let mut cfg: DebugBarConfig = ConfigLoader::new()
        .environment("local")
        .unwrap()
        .load()
        .unwrap()
        .config::<DebugBarConfig>()
        .unwrap()
        .as_ref()
        .clone();
    cfg.enabled = true;
    cfg.activation = activation;
    cfg
}

fn make_gate_app(
    activation: DebugBarActivation,
    owner: Option<&'static str>,
) -> (Router, [u8; 32], Arc<DebugStore>) {
    let state = AppState::default();
    let registry = TraceRegistry::for_state(&state).unwrap();
    registry.register(Arc::new(CorePanelsContributor));
    registry.register(Arc::new(DemoPluginContributor));

    let store = Arc::new(DebugStore::new(50, Duration::from_secs(60)));
    let cookie_key = [7_u8; 32];
    let config = Arc::new(test_config(activation));
    let custom_check: Option<DebugAccessCheck> = owner
        .map(|subj| Arc::new(move |_: &RequestContext| Some(subj.to_owned())) as DebugAccessCheck);

    let gate_state = Arc::new(DebugGateState {
        config,
        store: store.clone(),
        registry,
        is_dev: true,
        custom_check,
        cookie_key,
    });

    let app_routes = Router::new()
        .route(
            "/page",
            get(|| async {
                record(
                    TraceEntry::new("demo", "custom_op", "hello-plugin")
                        .with_duration_us(4200)
                        .with_field("secret", "top-secret-value"),
                );
                Html("<html><body><h1>Hello</h1></body></html>")
            }),
        )
        .route("/api", get(|| async { Json(json!({ "ok": true })) }))
        .merge(router(gate_state.clone()))
        .layer(DebugGateLayer::new(gate_state));

    (app_routes, cookie_key, store)
}

async fn send_req(app: &Router, mut req: Request<Body>) -> axum::http::Response<Body> {
    let ctx = RequestContext::new("req-test".to_owned(), AppState::default());
    req.extensions_mut().insert(ctx);
    app.clone().oneshot(req).await.unwrap()
}

#[test]
fn store_enforces_owner_isolation_and_capacity() {
    let store = DebugStore::new(2, Duration::from_secs(60));
    let reg = TraceRegistry::new();
    let th = kxed_core::debug_trace::TraceThresholds::default();

    for (id, owner) in [("t1", "alice"), ("t2", "bob"), ("t3", "alice")] {
        let snap = kxed_core::debug_trace::DebugTraceSnapshot {
            trace_id: id.to_owned(),
            owner_subject: owner.to_owned(),
            method: "GET".to_owned(),
            route: "/test".to_owned(),
            request_id: id.to_owned(),
            status: 200,
            duration_us: 1000,
            response_bytes: 128,
            truncated: false,
            spans: Vec::new(),
            logs: Vec::new(),
            panels: Default::default(),
        };
        store.push(crate::debug_bar::store::seal_snapshot(snap, &reg, &th));
    }

    // max_traces=2 淘汰了 t1，只剩 t2(bob) 与 t3(alice)。
    assert!(store.get_for_owner("alice", "t1").is_none());
    assert!(store.get_for_owner("alice", "t3").is_some());
    assert!(store.get_for_owner("alice", "t2").is_none());
    assert!(store.get_for_owner("bob", "t2").is_some());
    assert_eq!(store.list_for_owner("alice", 10).len(), 1);
    assert_eq!(store.clear_for_owner("alice"), 1);
    assert!(store.get_for_owner("bob", "t2").is_some());
}

#[tokio::test]
async fn unauthorized_request_gets_no_header_no_html_injection_and_403_on_api() {
    let (app, _, _) = make_gate_app(DebugBarActivation::Always, None);

    let res = send_req(&app, Request::get("/page").body(Body::empty()).unwrap()).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(res.headers().get(DEBUG_HEADER).is_none());
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let html = std::str::from_utf8(&body).unwrap();
    assert!(!html.contains("kxed-debug-root"));

    let api_res = send_req(
        &app,
        Request::get("/_debug/traces").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(api_res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn authorized_html_injects_csp_safe_bar_and_json_stays_untouched() {
    let (app, _, _) = make_gate_app(DebugBarActivation::Always, Some("admin:1"));

    let res = send_req(&app, Request::get("/page").body(Body::empty()).unwrap()).await;
    assert_eq!(res.status(), StatusCode::OK);
    let trace_id = res
        .headers()
        .get(DEBUG_HEADER)
        .expect("debug header present")
        .to_str()
        .unwrap()
        .to_owned();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let html = std::str::from_utf8(&body).unwrap();
    assert!(html.contains("id=\"kxed-debug-root\""));
    assert!(html.contains("src=\"/_debug/assets/kxed-debug.js\""));
    assert!(!html.contains("<script>"));

    // JSON 响应携带 X-Kxed-Debug-Id 但不注入 HTML。
    let json_res = send_req(&app, Request::get("/api").body(Body::empty()).unwrap()).await;
    assert!(json_res.headers().get(DEBUG_HEADER).is_some());
    let json_body = json_res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(json_body.as_ref(), br#"{"ok":true}"#);

    // 本人可以查询详情并看到插件自报的 demo 面板与脱敏字段。
    let detail = send_req(
        &app,
        Request::get(format!("/_debug/traces/{trace_id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(detail.status(), StatusCode::OK);
    let payload: serde_json::Value =
        serde_json::from_slice(&detail.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let demo_panel = payload["panels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["descriptor"]["id"] == "demo")
        .expect("plugin-contributed demo panel present");
    assert_eq!(demo_panel["snapshot"]["count"], 1);
    assert_eq!(
        demo_panel["snapshot"]["entries"][0]["fields"]["secret"],
        "[REDACTED]"
    );
}

#[tokio::test]
async fn cookie_activation_mode_requires_signed_cookie() {
    let (app, key, _) = make_gate_app(DebugBarActivation::Cookie, Some("admin:2"));

    // 未带激活 Cookie 时不注入、不采集。
    let plain = send_req(&app, Request::get("/page").body(Body::empty()).unwrap()).await;
    assert!(plain.headers().get(DEBUG_HEADER).is_none());

    // 伪造或他人 Cookie 均无效。
    let forged = send_req(
        &app,
        Request::get("/page")
            .header(header::COOKIE, "kxed_debug=1.deadbeef")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert!(forged.headers().get(DEBUG_HEADER).is_none());

    // 正确签名 Cookie 生效。
    let cookie_header = build_cookie_header("admin:2", &key, true, false);
    let pair = cookie_header.split(';').next().unwrap();
    let active = send_req(
        &app,
        Request::get("/page")
            .header(header::COOKIE, pair)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert!(active.headers().get(DEBUG_HEADER).is_some());

    // 畸形同名旧 Cookie 位于前方时，不掩盖后方有效签名 Cookie。
    let multi_cookie = format!("kxed_debug=broken; {pair}");
    let active_multi = send_req(
        &app,
        Request::get("/page")
            .header(header::COOKIE, multi_cookie)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert!(active_multi.headers().get(DEBUG_HEADER).is_some());

    // 无同源头与空 Host + Origin: http:// 均被拒绝；带自定义头允许清空。
    let csrf_fail = send_req(
        &app,
        Request::delete("/_debug/traces")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(csrf_fail.status(), StatusCode::FORBIDDEN);

    let csrf_empty_host = send_req(
        &app,
        Request::delete("/_debug/traces")
            .header(header::ORIGIN, "http://")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(csrf_empty_host.status(), StatusCode::FORBIDDEN);

    let csrf_ok = send_req(
        &app,
        Request::delete("/_debug/traces")
            .header("x-kxed-debug-action", "clear")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(csrf_ok.status(), StatusCode::OK);
}

#[test]
fn disabled_plugin_registers_no_routes() {
    let repo = ConfigLoader::new()
        .environment("prod")
        .unwrap()
        .load()
        .unwrap();
    let plugin = DebugBarPlugin::new();
    assert!(plugin.routes(&repo).unwrap().is_empty());
}

struct DenyAllAuthorizer;

impl kxed_core::auth::Authorizer for DenyAllAuthorizer {
    fn inspect<'a>(
        &'a self,
        _request: &'a kxed_core::auth::AuthzRequest,
    ) -> kxed_core::auth::BoxFuture<
        'a,
        Result<kxed_core::auth::AuthzDecision, kxed_core::auth::AuthzError>,
    > {
        Box::pin(async {
            Ok(kxed_core::auth::AuthzDecision::deny(
                Vec::new(),
                kxed_core::auth::DenyReason::NoMatchingPermit,
                0,
            ))
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a kxed_core::auth::FilterRequest,
    ) -> kxed_core::auth::BoxFuture<
        'a,
        Result<kxed_core::auth::FilterPlan, kxed_core::auth::AuthzError>,
    > {
        Box::pin(async { Ok(kxed_core::auth::FilterPlan::DenyAll) })
    }
}

#[tokio::test]
async fn dev_allow_anonymous_keeps_authenticated_subject_when_authorizer_denies() {
    let ctx = RequestContext::new("req-dev".to_owned(), AppState::default());
    let guard = kxed_core::request::GuardName::new("web").unwrap();
    let identity = kxed_core::request::Identity::new(guard, "demo", "session").unwrap();
    ctx.set_identity(Arc::new(identity)).unwrap();
    ctx.set_authorizer(Arc::new(DenyAllAuthorizer)).unwrap();

    let headers = axum::http::HeaderMap::new();
    let key = [3_u8; 32];

    let mut cfg = test_config(DebugBarActivation::Always);
    cfg.allow_anonymous_in_dev = true;
    let allowed = crate::debug_bar::access::evaluate_access(&ctx, &headers, &cfg, true, None, &key)
        .await
        .expect("dev + allow_anonymous_in_dev falls back to authenticated subject");
    assert_eq!(allowed.owner_subject, "web:demo");

    // 非 dev 环境维持严格 fail-closed。
    assert!(
        crate::debug_bar::access::evaluate_access(&ctx, &headers, &cfg, false, None, &key)
            .await
            .is_none()
    );

    // dev 但关闭 allow_anonymous_in_dev 时遵循 Authorizer 拒绝。
    cfg.allow_anonymous_in_dev = false;
    assert!(
        crate::debug_bar::access::evaluate_access(&ctx, &headers, &cfg, true, None, &key)
            .await
            .is_none()
    );
}

#[test]
fn check_config_and_process_local_surfaces_validate_production_auth_and_cluster_state() {
    use kxed_core::plugin::ProcessLocalProbe;

    // 生产环境开启 debug_bar 且无 AuthPlugin / custom_check 时在 check_config 即被拒绝。
    let prod_enabled = ConfigLoader::new()
        .environment("prod")
        .unwrap()
        .with_override("debug_bar.enabled", true)
        .unwrap()
        .load()
        .unwrap();
    let plugin = DebugBarPlugin::new();
    let err = plugin
        .check_config(&ProcessLocalProbe::new(prod_enabled.clone(), Vec::new()))
        .expect_err("prod debug_bar without authorizer fails check_config");
    assert!(err.is_configuration(), "{err}");

    // 提供 custom_check 后通过生产预检。
    let with_check = DebugBarPlugin::new().with_access_check(|_| Some("ops:1".to_owned()));
    with_check
        .check_config(&ProcessLocalProbe::new(prod_enabled.clone(), Vec::new()))
        .expect("custom_check passes check_config");

    // 启用态上报进程内表面；关闭态不上报。
    let surfaces = plugin
        .process_local_surfaces(&ProcessLocalProbe::new(prod_enabled, Vec::new()))
        .unwrap();
    assert_eq!(surfaces.len(), 1);
    assert_eq!(surfaces[0].surface, kxed_core::ProcessLocalSurface::Cache);

    let prod_disabled = ConfigLoader::new()
        .environment("prod")
        .unwrap()
        .load()
        .unwrap();
    assert!(
        plugin
            .process_local_surfaces(&ProcessLocalProbe::new(prod_disabled, Vec::new()))
            .unwrap()
            .is_empty()
    );
}

#[cfg(feature = "auth")]
#[tokio::test]
async fn allow_anonymous_in_dev_registers_anonymous_paths_and_bypasses_auth_401() {
    use crate::auth::AuthPlugin;
    use kxed_core::testing::PluginHarness;

    let mut running = PluginHarness::new()
        .config_override("auth.default_policy", "required")
        .config_override("debug_bar.enabled", true)
        .config_override("debug_bar.allow_anonymous_in_dev", true)
        .config_override("debug_bar.activation", "always")
        .plugin(AuthPlugin::new())
        .plugin(DebugBarPlugin::new())
        .boot_http(Router::new(), None)
        .await
        .expect("boot debug_bar with auth");
    let http = running.http().unwrap();

    let traces = http
        .clone()
        .oneshot(Request::get("/_debug/traces").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(traces.status(), StatusCode::OK);

    let i18n_resp = http
        .oneshot(Request::get("/_debug/i18n").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(i18n_resp.status(), StatusCode::OK);
    running.shutdown().await.unwrap();
}

#[cfg(feature = "i18n")]
#[test]
fn debug_bar_reuses_i18n_plugin_setup_instead_of_manual_accept_language() {
    use crate::i18n::{LanguageSetup, LocaleNegotiation};
    use kxed_i18n::Locale;

    let zh = Locale::parse("zh-CN").unwrap();
    let en = Locale::en();
    // 配置 DefaultFirst 且自定义 cookie 名，即使浏览器发送 Accept-Language: en-US 也必须遵循 I18nPlugin。
    let setup = LanguageSetup::new(zh.clone(), vec![zh, en], None)
        .with_cookie_name("custom_app_locale")
        .with_negotiation(LocaleNegotiation::DefaultFirst);
    let state = AppState::with_framework_state(setup).unwrap();

    let mut headers = axum::http::HeaderMap::new();
    headers.insert(header::ACCEPT_LANGUAGE, "en-US,en;q=0.9".parse().unwrap());
    let resolved = crate::debug_bar::i18n::resolve_debug_locale(
        &state,
        &headers,
        Some("/admin"),
        None,
        &axum::http::Extensions::new(),
    );
    assert_eq!(resolved, "zh-CN");

    // 携带自定义应用语言 cookie 切换到英文。
    headers.insert(header::COOKIE, "custom_app_locale=en".parse().unwrap());
    let switched = crate::debug_bar::i18n::resolve_debug_locale(
        &state,
        &headers,
        Some("/admin"),
        None,
        &axum::http::Extensions::new(),
    );
    assert_eq!(switched, "en");
}
