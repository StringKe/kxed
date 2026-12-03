use crate::support::Fixture;
use axum::body::Body;
use axum::http::header::CONTENT_TYPE;
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::command::{RouteInfo, RouteNames};
use kxed_core::garde::Validate;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::{AppCtx, ConfigLoader};
use kxed_plugins::templates::minijinja::{AutoEscape, Environment};
use kxed_plugins::templates::{
    AppCtxTemplates, EmbeddedTemplates, Rendered, TemplateFormErrors, TemplatesPlugin,
};
use serde_json::json;
use std::time::Duration;
use tower::ServiceExt;

async fn read_response(router: Router, path: &str) -> (StatusCode, Option<String>, String) {
    let request = Request::get(path).body(Body::empty()).unwrap();
    let response = router.oneshot(request).await.unwrap();
    let status = response.status();
    let content_type = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        content_type,
        String::from_utf8(body.to_vec()).unwrap(),
    )
}

fn route_names(entries: &[(&str, &str)]) -> RouteNames {
    let table: Vec<RouteInfo> = entries
        .iter()
        .map(|(name, path)| {
            let mut info = RouteInfo::http([], *path);
            info.name = Some((*name).to_owned());
            info
        })
        .collect();
    RouteNames::new(&table)
}

#[tokio::test]
async fn render_template_block_outputs_only_target_block_with_escaping_and_sanitized_errors() {
    let fixture = Fixture::new(&[
        (
            "layout.html",
            "<html><body><main>{% block content %}default{% endblock %}</main></body></html>",
        ),
        (
            "items.html",
            r#"{% extends "layout.html" %}{% block content %}<ul data-path="{{ kxed.path }}"><li>{{ item }}</li></ul>{% endblock %}"#,
        ),
    ]);
    let router = Router::new()
        .route(
            "/items/fragment",
            get(|ctx: AppCtx| async move {
                ctx.render_template_block(
                    "items.html",
                    "content",
                    json!({ "item": "<script>x</script>" }),
                )
            }),
        )
        .route(
            "/items/missing",
            get(|ctx: AppCtx| async move {
                ctx.render_template_block("items.html", "no_such_block", json!({}))
            }),
        );
    let mut running = fixture
        .harness()
        .plugin(TemplatesPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap();
    let http = running.http().unwrap();

    let (status, content_type, body) = read_response(http.clone(), "/items/fragment").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type.as_deref(), Some("text/html; charset=utf-8"));
    assert_eq!(
        body,
        r#"<ul data-path="&#x2f;items&#x2f;fragment"><li>&lt;script&gt;x&lt;&#x2f;script&gt;</li></ul>"#
    );
    assert!(!body.contains("<html>"));

    let (status, _, body) = read_response(http, "/items/missing").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&body).unwrap()["message"],
        "internal error"
    );
    assert!(!body.contains("no_such_block"));
    assert!(!body.contains("items.html"));
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn route_function_resolves_named_routes_and_rejects_unknown_or_missing_params() {
    let fixture = Fixture::new(&[
        (
            "links.html",
            r#"<a href="{{ route("home") }}">Home</a>|<a href="{{ route("posts.show", {"slug": slug}) }}">Post</a>"#,
        ),
        ("bad_name.html", r#"{{ route("unknown.route") }}"#),
        ("bad_param.html", r#"{{ route("posts.show") }}"#),
    ]);
    let mut running = fixture
        .harness()
        .plugin(TemplatesPlugin::new())
        .boot()
        .await
        .unwrap();
    running
        .app()
        .app_state()
        .insert(
            "test",
            route_names(&[("home", "/"), ("posts.show", "/posts/{slug}")]),
        )
        .unwrap();
    let rendered = running
        .app()
        .render_template("links.html", json!({ "slug": "hello world" }))
        .unwrap();
    assert_eq!(
        rendered.body(),
        r#"<a href="&#x2f;">Home</a>|<a href="&#x2f;posts&#x2f;hello%20world">Post</a>"#
    );

    for bad in ["bad_name.html", "bad_param.html"] {
        let err = running.app().render_template(bad, json!({})).unwrap_err();
        assert_eq!(err.status(), StatusCode::INTERNAL_SERVER_ERROR, "{bad}");
    }
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn template_form_errors_renders_directly_in_templates() {
    #[derive(Validate)]
    struct ContactForm {
        #[garde(length(min = 3))]
        name: String,
    }

    let fixture = Fixture::new(&[(
        "form.html",
        "{% if errors.name %}<span class=\"err\">{{ errors.name[0] }}</span>{% endif %}",
    )]);
    let mut running = fixture
        .harness()
        .plugin(TemplatesPlugin::new())
        .boot()
        .await
        .unwrap();
    let report = ContactForm {
        name: "a".to_owned(),
    }
    .validate()
    .unwrap_err();
    let errors = TemplateFormErrors::from_validation(&report);
    assert!(errors.has("name"));
    assert!(!errors.is_empty());

    let rendered = running
        .app()
        .render_template("form.html", json!({ "errors": &errors }))
        .unwrap();
    assert!(rendered.body().contains("<span class=\"err\">"));
    assert!(rendered.body().contains(errors.first("name").unwrap()));
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn with_request_context_extends_kxed_and_caller_keys_always_win() {
    let fixture = Fixture::new(&[(
        "page.html",
        "{{ kxed.path }}|{{ kxed.brand }}|{{ kxed.custom }}",
    )]);
    let router = Router::new()
        .route(
            "/auto",
            get(|ctx: AppCtx| async move { ctx.render_template("page.html", ()) }),
        )
        .route(
            "/override",
            get(|ctx: AppCtx| async move {
                ctx.render_template(
                    "page.html",
                    json!({ "kxed": { "brand": "CallerBrand", "custom": "from-handler" } }),
                )
            }),
        );
    let plugin = TemplatesPlugin::new().with_request_context(|_ctx, map| {
        map.insert("brand".to_owned(), json!("kxed"));
        map.insert("custom".to_owned(), json!("from-extender"));
    });
    let mut running = fixture
        .harness()
        .plugin(plugin)
        .boot_http(router, None)
        .await
        .unwrap();
    let http = running.http().unwrap();

    let (status, _, body) = read_response(http.clone(), "/auto").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "&#x2f;auto|kxed|from-extender");

    let (status, _, body) = read_response(http, "/override").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "&#x2f;override|CallerBrand|from-handler");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn embedded_templates_boot_without_disk_dir_and_preserve_forced_escaping() {
    let root = tempfile::tempdir().unwrap();
    let absent = root.path().join("does_not_exist");

    let plugin = TemplatesPlugin::new()
        .with_embedded(&[
            ("base.html", "<div>{% block body %}{% endblock %}</div>"),
            (
                "home.html",
                r#"{% extends "base.html" %}{% block body %}{{ value }}{% endblock %}"#,
            ),
            ("feed.xml", "<item>{{ value }}</item>"),
        ])
        .with_env(|env: &mut Environment<'static>| {
            env.set_auto_escape_callback(|_| AutoEscape::None);
        });

    let config = ConfigLoader::testing()
        .with_override("templates.dir", absent.display().to_string())
        .and_then(|l| l.load())
        .unwrap();
    plugin
        .check_config(&ProcessLocalProbe::new(config, Vec::new()))
        .expect("embedded plugin passes check_config without disk dir");

    let mut running = kxed_core::testing::PluginHarness::new()
        .config_override("templates.dir", absent.display().to_string())
        .plugin(plugin)
        .boot()
        .await
        .unwrap();
    let html = running
        .app()
        .render_template("home.html", json!({ "value": "<b>x</b>" }))
        .unwrap();
    assert_eq!(html.body(), "<div>&lt;b&gt;x&lt;&#x2f;b&gt;</div>");
    assert_eq!(html.content_type(), "text/html; charset=utf-8");

    let xml = running
        .app()
        .render_template("feed.xml", json!({ "value": "<a>" }))
        .unwrap();
    assert_eq!(xml.body(), "<item>&lt;a&gt;</item>");
    assert_eq!(xml.content_type(), "application/xml; charset=utf-8");

    let traversal = running.app().render_template("../home.html", ());
    assert!(traversal.is_err());
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn embedded_templates_use_disk_autoreload_when_dir_exists_and_autoreload_is_on() {
    let fixture = Fixture::new(&[("page.html", "from-disk-v1")]);
    let plugin = TemplatesPlugin::new().with_embedded_templates(EmbeddedTemplates::from_map([(
        "page.html",
        "from-embedded",
    )]));
    let mut running = fixture
        .harness()
        .config_override("templates.autoreload", true)
        .plugin(plugin)
        .boot()
        .await
        .unwrap();

    let first = running.app().render_template("page.html", ()).unwrap();
    assert_eq!(first.body(), "from-disk-v1");

    fixture.write("page.html", "from-disk-v2");
    const POLL_STEP: Duration = Duration::from_millis(50);
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    loop {
        let rendered: Rendered = running.app().render_template("page.html", ()).unwrap();
        if rendered.body() == "from-disk-v2" {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "autoreload did not pick up disk change"
        );
        tokio::time::sleep(POLL_STEP).await;
    }
    running.shutdown().await.unwrap();
}
