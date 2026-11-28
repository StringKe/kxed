//! `with_error_pages`：浏览器请求的 4xx、5xx 换成模板页，JSON 请求、handler 自己的 HTML 与缺模板时保持原响应；认证与授权 stage 在外层拒绝的 401、403 同样换成模板页。

use crate::support::Fixture;
use axum::body::Body;
use axum::extract::Request as AxumRequest;
use axum::http::header::{HeaderName, ACCEPT, CONTENT_TYPE, VARY, WWW_AUTHENTICATE};
use axum::http::{HeaderValue, Request, StatusCode};
use axum::middleware::{from_fn, Next};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::plugin::{HttpStage, Plugin, PluginResult, PluginRun};
use kxed_core::testing::RunningPluginHarness;
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::templates::{AppCtxTemplates, Rendered, TemplatesPlugin};
use tower::ServiceExt;

const BROWSER: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";

/// 在 Authentication 与 Authorization stage 各拒绝一个路径，等价于真实认证与授权中间件在外层返回 401、403。
struct Gatekeeper;

impl Plugin for Gatekeeper {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.http_transform(HttpStage::Authentication, |graphs| {
            graphs.map_main(|router| {
                router.layer(from_fn(|request: AxumRequest, next: Next| async move {
                    if request.uri().path() != "/login-required" {
                        return next.run(request).await;
                    }
                    let mut response = AppErr::unauthorized().into_response();
                    response
                        .headers_mut()
                        .insert(WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
                    response
                }))
            })
        })?;
        ctx.http_transform(HttpStage::Authorization, |graphs| {
            graphs.map_main(|router| {
                router.layer(from_fn(|request: AxumRequest, next: Next| async move {
                    match request.uri().path() {
                        "/staff" => AppErr::forbidden().into_response(),
                        _ => next.run(request).await,
                    }
                }))
            })
        })
    }
}

fn router() -> Router {
    let reachable = || get(|| async { "reached" });
    Router::new()
        .route("/login-required", reachable())
        .route("/staff", reachable())
        .route(
            "/missing",
            get(|| async { Err::<(), _>(AppErr::not_found()) }),
        )
        .route(
            "/unprocessable",
            get(|| async { Err::<(), _>(AppErr::unprocessable("bad shape")) }),
        )
        .route(
            "/conflict",
            get(|| async { Err::<(), _>(AppErr::conflict("taken")) }),
        )
        .route(
            "/broken",
            get(|| async { Err::<(), _>(AppErr::internal("ledger row 42 is corrupt")) }),
        )
        .route(
            "/own-page",
            get(|ctx: AppCtx| async move {
                let page: Rendered = ctx.render_template("own.html", ())?;
                Ok::<_, AppErr>((StatusCode::NOT_FOUND, page))
            }),
        )
}

/// `errors/` 有 401、403、404 与 5xx 四页；409 的模板语法错误，422 两级都没有。
async fn boot() -> (Fixture, RunningPluginHarness) {
    let fixture = Fixture::new(&[("own.html", "<p>own</p>")]);
    std::fs::create_dir(fixture.dir().join("errors")).unwrap();
    for status in [401, 403, 404] {
        fixture.write(
            &format!("errors/{status}.html"),
            "<h1>{{ status }} page</h1><p>{{ code }}</p><p>{{ request_id }}</p>",
        );
    }
    fixture.write(
        "errors/5xx.html",
        "<h1>{{ status }} server</h1><p>{{ code }}</p><p>{{ request_id }}</p>",
    );
    fixture.write("errors/409.html", "{% if %}");
    let running = fixture
        .harness()
        .plugin(Gatekeeper)
        .plugin(TemplatesPlugin::new().with_error_pages("errors"))
        .boot_http(router(), None)
        .await
        .unwrap();
    (fixture, running)
}

struct Seen {
    status: StatusCode,
    content_type: String,
    vary: String,
    www_authenticate: String,
    body: String,
}

async fn fetch(running: &RunningPluginHarness, path: &str, accept: &str) -> Seen {
    let request = Request::get(path)
        .header(ACCEPT, accept)
        .body(Body::empty())
        .unwrap();
    let response = running.http().unwrap().oneshot(request).await.unwrap();
    let status = response.status();
    let header = |name: HeaderName| {
        response
            .headers()
            .get(name)
            .map(|value: &HeaderValue| value.to_str().unwrap().to_owned())
            .unwrap_or_default()
    };
    let (content_type, vary) = (header(CONTENT_TYPE), header(VARY));
    let www_authenticate = header(WWW_AUTHENTICATE);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    Seen {
        status,
        content_type,
        vary,
        www_authenticate,
        body: String::from_utf8(body.to_vec()).unwrap(),
    }
}

#[tokio::test]
async fn error_pages_render_the_status_page_or_the_class_page_for_a_browser() {
    let (_fixture, mut running) = boot().await;

    let missing = fetch(&running, "/missing", BROWSER).await;
    let unmatched = fetch(&running, "/nowhere", BROWSER).await;
    let broken = fetch(&running, "/broken", BROWSER).await;
    running.shutdown().await.unwrap();

    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.content_type, "text/html; charset=utf-8");
    assert_eq!(missing.vary, "accept");
    assert!(
        missing
            .body
            .starts_with("<h1>404 page</h1><p>not_found</p><p>plugin-harness-"),
        "{}",
        missing.body
    );
    assert_eq!(unmatched.status, StatusCode::NOT_FOUND);
    assert!(
        unmatched.body.starts_with("<h1>404 page</h1><p></p>"),
        "{}",
        unmatched.body
    );
    assert_eq!(broken.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(
        broken.body.starts_with("<h1>500 server</h1>"),
        "{}",
        broken.body
    );
    assert!(!broken.body.contains("ledger row 42"), "{}", broken.body);
}

#[tokio::test]
async fn error_pages_leave_json_requests_and_handler_html_unchanged() {
    let (_fixture, mut running) = boot().await;

    let json = fetch(&running, "/missing", "application/json").await;
    let any = fetch(&running, "/missing", "*/*").await;
    let own = fetch(&running, "/own-page", BROWSER).await;
    running.shutdown().await.unwrap();

    for seen in [&json, &any] {
        assert_eq!(seen.status, StatusCode::NOT_FOUND);
        assert_eq!(seen.content_type, "application/json");
        assert_eq!(seen.vary, "accept");
        assert!(seen.body.contains("\"not_found\""), "{}", seen.body);
    }
    assert_eq!(own.status, StatusCode::NOT_FOUND);
    assert_eq!(own.body, "<p>own</p>");
    assert_eq!(own.vary, "");
}

#[tokio::test]
async fn error_pages_cover_rejections_returned_by_the_authentication_and_authorization_stages() {
    let (_fixture, mut running) = boot().await;

    let unauthorized = fetch(&running, "/login-required", BROWSER).await;
    let forbidden = fetch(&running, "/staff", BROWSER).await;
    let json = fetch(&running, "/login-required", "application/json").await;
    running.shutdown().await.unwrap();

    for (seen, status, code) in [
        (&unauthorized, StatusCode::UNAUTHORIZED, "unauthorized"),
        (&forbidden, StatusCode::FORBIDDEN, "forbidden"),
    ] {
        assert_eq!(seen.status, status);
        assert_eq!(seen.content_type, "text/html; charset=utf-8");
        assert_eq!(seen.vary, "accept");
        let expected = format!(
            "<h1>{} page</h1><p>{code}</p><p>plugin-harness-",
            status.as_u16()
        );
        assert!(seen.body.starts_with(&expected), "{}", seen.body);
    }
    assert_eq!(unauthorized.www_authenticate, "Bearer");
    assert_eq!(json.status, StatusCode::UNAUTHORIZED);
    assert_eq!(json.content_type, "application/json");
    assert_eq!(json.vary, "accept");
    assert!(json.body.contains("\"unauthorized\""), "{}", json.body);
}

#[tokio::test]
async fn error_pages_fall_back_to_the_original_response_without_a_usable_template() {
    let (_fixture, mut running) = boot().await;

    let unprocessable = fetch(&running, "/unprocessable", BROWSER).await;
    let conflict = fetch(&running, "/conflict", BROWSER).await;
    running.shutdown().await.unwrap();

    assert_eq!(unprocessable.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        unprocessable.body.contains("bad shape"),
        "{}",
        unprocessable.body
    );
    assert_eq!(conflict.status, StatusCode::CONFLICT);
    assert!(conflict.body.contains("taken"), "{}", conflict.body);
    assert!(!conflict.content_type.starts_with("text/html"));
}
