//! `with_error_pages`：浏览器请求的 4xx、5xx 换成模板页，JSON 请求、handler 自己的 HTML 与缺模板时保持原响应。

use crate::support::Fixture;
use axum::body::Body;
use axum::http::header::{HeaderName, ACCEPT, CONTENT_TYPE, VARY};
use axum::http::{HeaderValue, Request, StatusCode};
use axum::routing::get;
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::testing::RunningPluginHarness;
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_templates::{AppCtxTemplates, Rendered, TemplatesPlugin};
use tower::ServiceExt;

const BROWSER: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";

fn router() -> Router {
    Router::new()
        .route(
            "/missing",
            get(|| async { Err::<(), _>(AppErr::not_found()) }),
        )
        .route(
            "/forbidden",
            get(|| async { Err::<(), _>(AppErr::forbidden()) }),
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

/// `errors/` 只有 404 与 5xx 两页；409 的模板语法错误，403 两级都没有。
async fn boot() -> (Fixture, RunningPluginHarness) {
    let fixture = Fixture::new(&[("own.html", "<p>own</p>")]);
    std::fs::create_dir(fixture.dir().join("errors")).unwrap();
    fixture.write(
        "errors/404.html",
        "<h1>{{ status }} page</h1><p>{{ code }}</p><p>{{ request_id }}</p>",
    );
    fixture.write(
        "errors/5xx.html",
        "<h1>{{ status }} server</h1><p>{{ code }}</p><p>{{ request_id }}</p>",
    );
    fixture.write("errors/409.html", "{% if %}");
    let running = fixture
        .harness()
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
    let body = response.into_body().collect().await.unwrap().to_bytes();
    Seen {
        status,
        content_type,
        vary,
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
async fn error_pages_fall_back_to_the_original_response_without_a_usable_template() {
    let (_fixture, mut running) = boot().await;

    let forbidden = fetch(&running, "/forbidden", BROWSER).await;
    let conflict = fetch(&running, "/conflict", BROWSER).await;
    running.shutdown().await.unwrap();

    assert_eq!(forbidden.status, StatusCode::FORBIDDEN);
    assert!(
        forbidden.body.contains("\"forbidden\""),
        "{}",
        forbidden.body
    );
    assert_eq!(conflict.status, StatusCode::CONFLICT);
    assert!(conflict.body.contains("taken"), "{}", conflict.body);
    assert!(!conflict.content_type.starts_with("text/html"));
}
