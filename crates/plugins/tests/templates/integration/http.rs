use crate::support::Fixture;
use axum::body::Body;
use axum::extract::Path;
use axum::http::header::CONTENT_TYPE;
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::templates::{AppCtxTemplates, Rendered, TemplatesPlugin};
use tower::ServiceExt;

async fn page(ctx: AppCtx, Path(name): Path<String>) -> Result<Rendered, AppErr> {
    ctx.render_template(&name, serde_json::json!({ "title": "<b>home</b>" }))
}

#[tokio::test]
async fn handlers_send_the_template_content_type_and_hide_failures_behind_a_generic_500() {
    let fixture = Fixture::new(&[
        ("home.html", "<h1>{{ title }}</h1>"),
        ("robots.txt", "{{ title }}"),
        ("broken.html", "{% if %}"),
        ("raises.html", "{{ no_such_function() }}"),
    ]);
    let router = Router::new().route("/{name}", get(page));
    let mut running = fixture
        .harness()
        .plugin(TemplatesPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    let fetch = |name: &'static str| {
        let http = http.clone();
        async move {
            let request = Request::get(format!("/{name}"))
                .body(Body::empty())
                .unwrap();
            let response = http.oneshot(request).await.unwrap();
            let status = response.status();
            let content_type = response.headers().get(CONTENT_TYPE).cloned();
            let body = response.into_body().collect().await.unwrap().to_bytes();
            (
                status,
                content_type,
                String::from_utf8(body.to_vec()).unwrap(),
            )
        }
    };

    let (status, content_type, body) = fetch("home.html").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type.unwrap(), "text/html; charset=utf-8");
    assert_eq!(body, "<h1>&lt;b&gt;home&lt;&#x2f;b&gt;</h1>");

    let (status, content_type, body) = fetch("robots.txt").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type.unwrap(), "text/plain; charset=utf-8");
    assert_eq!(body, "<b>home</b>");

    let dir = fixture.dir();
    let root = fixture.root.path().to_str().unwrap().to_owned();
    for name in ["missing.html", "broken.html", "raises.html"] {
        let (status, _, body) = fetch(name).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{name}");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&body).unwrap()["message"],
            "internal error",
            "{name}"
        );
        assert!(!body.contains(&root) && !body.contains(dir.to_str().unwrap()));
        assert!(!body.contains(name));
    }
    running.shutdown().await.unwrap();
}
