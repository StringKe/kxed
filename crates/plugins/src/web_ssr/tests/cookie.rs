use super::*;
use crate::web_ssr::{
    SsrContributeCtx, SsrContribution, SsrContributor, SsrCookiePolicy, SsrSetCookie, WebSsrPlugin,
    push_response_cookie,
};
use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, COOKIE, SET_COOKIE, VARY};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use futures_util::future::BoxFuture;
use garde::Validate;
use kxed_core::utoipa::{self, ToSchema};
use kxed_core::{AppCtx, AppErr, GuardName, Identity, RequestContext};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;

#[derive(Deserialize, Serialize, Validate, ToSchema)]
struct PrefInput {
    #[garde(skip)]
    pref: String,
}

#[kxed_runtime::procedure::query(name = "web_ssr_cookie_test.set_pref", public)]
async fn set_pref_proc(ctx: &AppCtx, input: PrefInput) -> Result<String, AppErr> {
    push_response_cookie(ctx, SsrSetCookie::new("proc_pref", input.pref.clone()));
    Ok(input.pref)
}

struct CookieContributor;

impl SsrContributor for CookieContributor {
    fn namespace(&self) -> &str {
        "prefs"
    }

    fn contribute<'a>(
        &'a self,
        _ctx: &'a SsrContributeCtx<'a>,
    ) -> BoxFuture<'a, Result<SsrContribution, AppErr>> {
        Box::pin(async move {
            Ok(SsrContribution::new(json!({ "source": "plugin" }), true)
                .with_header(
                    HeaderName::from_static("x-ssr-contrib"),
                    HeaderValue::from_static("active"),
                )
                .with_cookie(SsrSetCookie::new("contrib_ab", "variant_b")))
        })
    }
}

#[test]
fn cookie_policy_strips_auth_cookies_and_respects_allow_deny_expose_all() {
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        COOKIE,
        HeaderValue::from_static(
            "id=secret_sid; kxed_session=enc123; acme_session=xyz; theme=dark; locale=zh-CN",
        ),
    );
    let extra = vec!["acme_session".to_owned()];

    let default_policy = SsrCookiePolicy::new();
    let exposed = default_policy.extract(&headers, &extra);
    assert_eq!(exposed.get("theme").map(String::as_str), Some("dark"));
    assert_eq!(exposed.get("locale").map(String::as_str), Some("zh-CN"));
    assert!(!exposed.contains_key("id"));
    assert!(!exposed.contains_key("kxed_session"));
    assert!(!exposed.contains_key("acme_session"));

    let allow_only = SsrCookiePolicy::new().allow_cookies(["theme"]);
    let exposed_allow = allow_only.extract(&headers, &extra);
    assert_eq!(exposed_allow.len(), 1);
    assert_eq!(exposed_allow.get("theme").map(String::as_str), Some("dark"));

    let denied = SsrCookiePolicy::new().deny_cookies(["locale"]);
    let exposed_deny = denied.extract(&headers, &extra);
    assert!(exposed_deny.contains_key("theme"));
    assert!(!exposed_deny.contains_key("locale"));

    let all = SsrCookiePolicy::new()
        .expose_all_cookies(true)
        .deny_cookies(["acme_session"]);
    let exposed_all = all.extract(&headers, &extra);
    assert!(exposed_all.contains_key("id"));
    assert!(exposed_all.contains_key("kxed_session"));
    assert!(!exposed_all.contains_key("acme_session"));
}

#[tokio::test]
async fn merges_three_way_set_cookies_and_sets_vary_and_private_no_store() {
    let ssr_js = r#"
        export async function render(req) {
            const p = await __kxed_ssr_call('web_ssr_cookie_test.set_pref', JSON.stringify({ pref: 'compact' }), '{}');
            __kxed_ssr_response(JSON.stringify({
                setCookies: [{ name: 'ssr_theme', value: req.cookies.theme || 'light', path: '/' }]
            }));
            return {
                status: 200,
                html: `<div data-theme="${req.cookies.theme || 'light'}" data-pref=${p}></div>`
            };
        }
    "#;
    let dir = make_ssr_dir(ssr_js);
    let (mut running, router) = boot_web_ssr(
        WebSsrPlugin::new()
            .with_dir(dir.path())
            .with_origin("https://app.test")
            .with_pool_size(1)
            .with_contributor(CookieContributor),
    )
    .await;

    let resp = get_response(
        &router,
        Request::get("/")
            .header(COOKIE, "id=topsecret; theme=dark")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()["x-ssr-contrib"], "active");
    let vary = resp.headers()[VARY].to_str().unwrap();
    assert!(vary.contains("Cookie"), "expected Vary: Cookie, got {vary}");
    assert_eq!(resp.headers()[CACHE_CONTROL], "private, no-store");

    let set_cookies: Vec<String> = resp
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().to_owned())
        .collect();
    assert!(set_cookies.iter().any(|c| c.starts_with("ssr_theme=dark")));
    assert!(
        set_cookies
            .iter()
            .any(|c| c.starts_with("contrib_ab=variant_b"))
    );
    assert!(
        set_cookies
            .iter()
            .any(|c| c.starts_with("proc_pref=compact"))
    );

    let body = read_body_string(resp).await;
    assert!(body.contains(r#"data-theme="dark""#), "{body}");
    assert!(!body.contains("topsecret"), "auth cookie leaked into HTML");

    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn authenticated_request_forces_private_no_store_even_without_exposed_cookies() {
    let ssr_js = r#"
        export async function render(req) {
            return { status: 200, html: `<span>${req.context.viewer.id}</span>` };
        }
    "#;
    let dir = make_ssr_dir(ssr_js);
    let (mut running, router) = boot_web_ssr(
        WebSsrPlugin::new()
            .with_dir(dir.path())
            .with_origin("https://app.test")
            .with_pool_size(1),
    )
    .await;

    let rc = RequestContext::new("req-auth-1", running.app_state());
    let id = Identity::new(GuardName::new("user").unwrap(), "u_42", "session").unwrap();
    rc.set_identity(Arc::new(id)).unwrap();
    let mut req = Request::get("/").body(Body::empty()).unwrap();
    req.extensions_mut().insert(rc);

    let resp = get_response(&router, req).await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()[CACHE_CONTROL], "private, no-store");
    let body = read_body_string(resp).await;
    assert!(body.contains("<span>u_42</span>"), "{body}");

    running.shutdown().await.expect("shutdown");
}
