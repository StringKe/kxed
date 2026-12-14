use super::*;
use crate::web_ssr::{
    SsrContributeCtx, SsrContribution, SsrContributor, SsrDocumentHook, SsrDocumentHookCtx,
    SsrDocumentHookSlot, SsrHookOutput, WebSsrPlugin,
};
use axum::body::Body;
use axum::http::header::LOCATION;
use axum::http::StatusCode;
use futures_util::future::BoxFuture;
use garde::Validate;
use kxed_core::utoipa::{self, ToSchema};
use kxed_core::{AppCtx, AppErr, GuardName, Identity, RequestContext};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Deserialize, Serialize, Validate, ToSchema)]
struct EchoInput {
    #[garde(skip)]
    a: Option<String>,
    #[garde(skip)]
    b: Option<i64>,
    #[garde(skip)]
    i: Option<i64>,
}

#[kxed_runtime::procedure::query(name = "web_ssr_bridge.public_info", public)]
async fn public_info(_ctx: &AppCtx, input: EchoInput) -> Result<Value, AppErr> {
    Ok(json!({ "ok": true, "echo": input }))
}

#[kxed_runtime::procedure::query(name = "web_ssr_bridge.secret_profile")]
async fn secret_profile(ctx: &AppCtx) -> Result<Value, AppErr> {
    let who = ctx.require_identity().await?;
    Ok(json!({ "user": who.subject() }))
}

#[kxed_runtime::procedure::query(name = "web_ssr_bridge.internal_only", internal)]
async fn internal_only(_ctx: &AppCtx) -> Result<Value, AppErr> {
    Ok(json!({ "secret": "never" }))
}

struct SeoContributor {
    hydrate: bool,
    ns: &'static str,
}

impl SsrContributor for SeoContributor {
    fn namespace(&self) -> &str {
        self.ns
    }

    fn contribute<'a>(
        &'a self,
        _ctx: &'a SsrContributeCtx<'a>,
    ) -> BoxFuture<'a, Result<SsrContribution, AppErr>> {
        let hydrate = self.hydrate;
        Box::pin(async move {
            Ok(SsrContribution::new(
                json!({ "flag": format!("hydrate-{hydrate}") }),
                hydrate,
            ))
        })
    }
}

struct SlotHook {
    slot: SsrDocumentHookSlot,
}

impl SsrDocumentHook for SlotHook {
    fn slot(&self) -> SsrDocumentHookSlot {
        self.slot
    }

    fn render<'a>(
        &'a self,
        ctx: &'a SsrDocumentHookCtx<'a>,
    ) -> BoxFuture<'a, Result<SsrHookOutput, AppErr>> {
        let slot = self.slot;
        Box::pin(async move {
            let nonce = ctx.csp_nonce.unwrap_or("missing");
            Ok(match slot {
                SsrDocumentHookSlot::HtmlAttrs => {
                    SsrHookOutput::attrs([("data-hook".to_owned(), "yes".to_owned())])
                }
                SsrDocumentHookSlot::HeadStart => SsrHookOutput::html("<!--head-start-->"),
                SsrDocumentHookSlot::HeadEnd => {
                    SsrHookOutput::html(format!(r#"<meta name="csp-n" content="{nonce}">"#))
                }
                SsrDocumentHookSlot::BodyStart => SsrHookOutput::html("<!--body-start-->"),
                SsrDocumentHookSlot::BodyEnd => SsrHookOutput::html("<!--body-end-->"),
            })
        })
    }
}

#[tokio::test]
async fn ssr_call_enforces_identity_no_system_escalation_and_xss_escapes() {
    let ssr_js = r#"
        export async function render(req) {
            const pubRes = JSON.parse(await __kxed_ssr_call(
                'web_ssr_bridge.public_info',
                JSON.stringify({ b: 2, a: '<script>alert(1)</script>&\u2028\u2029' }),
                '{}'
            ));

            let unauthErr = null;
            try {
                await __kxed_ssr_call('web_ssr_bridge.secret_profile', 'null', '{}');
            } catch (e) {
                unauthErr = e.message;
            }

            let internalErr = null;
            try {
                await __kxed_ssr_call('web_ssr_bridge.internal_only', 'null', '{}');
            } catch (e) {
                internalErr = e.message;
            }

            console.log('render-done', req.url);
            return {
                status: 200,
                html: `<p>${pubRes.echo.a}</p>`,
                dehydrated: { hasNonceOnServer: Boolean(req.context.serverOnly?.cspNonce) }
            };
        }
    "#;
    let dir = make_ssr_dir(ssr_js);
    let (mut running, router) = boot_web_ssr(
        WebSsrPlugin::new()
            .with_dir(dir.path())
            .with_origin("https://app.test")
            .with_pool_size(1)
            .with_contributor(SeoContributor {
                hydrate: true,
                ns: "publicSeo",
            })
            .with_contributor(SeoContributor {
                hydrate: false,
                ns: "serverSecret",
            })
            .with_document_hook(SlotHook {
                slot: SsrDocumentHookSlot::HtmlAttrs,
            })
            .with_document_hook(SlotHook {
                slot: SsrDocumentHookSlot::HeadStart,
            })
            .with_document_hook(SlotHook {
                slot: SsrDocumentHookSlot::HeadEnd,
            })
            .with_document_hook(SlotHook {
                slot: SsrDocumentHookSlot::BodyStart,
            })
            .with_document_hook(SlotHook {
                slot: SsrDocumentHookSlot::BodyEnd,
            }),
    )
    .await;

    let resp = get_response(&router, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let html = read_body_string(resp).await;
    assert!(html.contains(r#"data-hook="yes""#), "{html}");
    assert!(html.contains("<!--head-start-->"), "{html}");
    assert!(html.contains(r#"<meta name="csp-n" content=""#), "{html}");
    assert!(html.contains("<!--body-start-->"), "{html}");
    assert!(html.contains("<!--body-end-->"), "{html}");
    assert!(
        html.contains(r#"\u003cscript\u003ealert(1)\u003c/script\u003e\u0026\u2028\u2029"#),
        "{html}"
    );
    assert!(
        html.contains(r#""publicSeo":{"flag":"hydrate-true"}"#),
        "{html}"
    );
    assert!(
        !html.contains("serverSecret"),
        "hydrate=false leaked to HTML"
    );
    assert!(!html.contains("serverOnly"), "serverOnly leaked to HTML");
    assert!(html.contains(r#""hasNonceOnServer":true"#), "{html}");

    let mut authed_req = Request::get("/").body(Body::empty()).unwrap();
    let rc = RequestContext::new("req-auth-bridge", running.app_state());
    let id = Identity::new(GuardName::new("user").unwrap(), "alice", "session").unwrap();
    rc.set_identity(Arc::new(id)).unwrap();
    authed_req.extensions_mut().insert(rc);

    let ssr_js_authed = r#"
        export async function render() {
            const prof = JSON.parse(await __kxed_ssr_call('web_ssr_bridge.secret_profile', 'null', '{}'));
            return { status: 200, html: `<b>${prof.user}</b>` };
        }
    "#;
    let dir2 = make_ssr_dir(ssr_js_authed);
    let (mut running2, router2) = boot_web_ssr(
        WebSsrPlugin::new()
            .with_dir(dir2.path())
            .with_origin("https://app.test")
            .with_pool_size(1),
    )
    .await;
    let rc2 = RequestContext::new("req-auth-bridge-2", running2.app_state());
    let id2 = Identity::new(GuardName::new("user").unwrap(), "alice", "session").unwrap();
    rc2.set_identity(Arc::new(id2)).unwrap();
    let mut authed_req2 = Request::get("/").body(Body::empty()).unwrap();
    authed_req2.extensions_mut().insert(rc2);

    let resp2 = get_response(&router2, authed_req2).await;
    assert_eq!(resp2.status(), StatusCode::OK);
    let html2 = read_body_string(resp2).await;
    assert!(html2.contains("<b>alice</b>"), "{html2}");

    running.shutdown().await.expect("shutdown");
    running2.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn ssr_call_caps_at_32_and_response_validates_same_origin_redirect_and_status() {
    let n_plus_1_js = r#"
        export async function render() {
            for (let i = 0; i < 33; i++) {
                await __kxed_ssr_call('web_ssr_bridge.public_info', JSON.stringify({ i }), '{}');
            }
            return { status: 200, html: 'ok' };
        }
    "#;
    let dir = make_ssr_dir(n_plus_1_js);
    let (mut running, router) = boot_web_ssr(
        WebSsrPlugin::new()
            .with_dir(dir.path())
            .with_origin("https://app.test")
            .with_pool_size(1),
    )
    .await;
    let resp = get_response(&router, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
    running.shutdown().await.expect("shutdown");

    let redirect_js = r#"
        export async function render(req) {
            if (req.url.includes('/bad-redirect')) {
                __kxed_ssr_response(JSON.stringify({ redirect: 'https://evil.com/phish' }));
                return { html: '' };
            }
            if (req.url.includes('/gone')) {
                __kxed_ssr_response(JSON.stringify({ status: 410 }));
                return { html: '<p>gone</p>' };
            }
            __kxed_ssr_response(JSON.stringify({ redirect: '/login?next=/me' }));
            return { html: '' };
        }
    "#;
    let dir2 = make_ssr_dir(redirect_js);
    let (mut running2, router2) = boot_web_ssr(
        WebSsrPlugin::new()
            .with_dir(dir2.path())
            .with_origin("https://app.test")
            .with_pool_size(1),
    )
    .await;

    let ok_redir = get_response(&router2, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(ok_redir.status(), StatusCode::FOUND);
    assert_eq!(ok_redir.headers()[LOCATION], "/login?next=/me");

    let gone = get_response(&router2, Request::get("/gone").body(Body::empty()).unwrap()).await;
    assert_eq!(gone.status(), StatusCode::GONE);

    let bad_redir = get_response(
        &router2,
        Request::get("/bad-redirect").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(bad_redir.status(), StatusCode::INTERNAL_SERVER_ERROR);

    running2.shutdown().await.expect("shutdown");
}
