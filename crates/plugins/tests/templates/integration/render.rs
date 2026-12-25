use crate::support::Fixture;
use kxed_core::http::header::CONTENT_TYPE;
use kxed_core::http::response::IntoResponse;
use kxed_core::{CallFailure, FailureClass, StatusCode};
use kxed_plugins::templates::minijinja::{AutoEscape, Environment};
use kxed_plugins::templates::{AppCtxTemplates, Templates, TemplatesPlugin};
use serde_json::json;

const PAYLOAD: &str = "<script>alert(\"x\")</script>";

const ESCAPED: &str = "&lt;script&gt;alert(&quot;x&quot;)&lt;&#x2f;script&gt;";
const HTML: &str = "text/html; charset=utf-8";
const XML: &str = "application/xml; charset=utf-8";
const TEXT: &str = "text/plain; charset=utf-8";

#[tokio::test]
async fn escaping_and_content_type_follow_the_same_template_name_rule() {
    let cases = [
        ("page.html", HTML, true),
        ("page.htm", HTML, true),
        ("Upper.HTML", HTML, true),
        ("profile.html.j2", HTML, true),
        ("profile.htm.jinja", HTML, true),
        ("profile.html.jinja2", HTML, true),
        ("feed.xml", XML, true),
        ("feed.xml.j2", XML, true),
        ("note.txt", TEXT, false),
        ("note.txt.j2", TEXT, false),
        ("plain.j2", TEXT, false),
    ];
    let files: Vec<(&str, &str)> = cases
        .iter()
        .map(|(name, _, _)| (*name, "{{ value }}"))
        .collect();
    let fixture = Fixture::new(&files);
    let mut running = fixture
        .harness()
        .plugin(TemplatesPlugin::new())
        .boot()
        .await
        .unwrap();
    let context = json!({ "value": PAYLOAD });
    for (name, content_type, escaped) in cases {
        let rendered = running.app().render_template(name, &context).unwrap();
        let expected = if escaped { ESCAPED } else { PAYLOAD };
        assert_eq!(rendered.body(), expected, "{name}");
        assert_eq!(rendered.content_type(), content_type, "{name}");
        let response = rendered.into_response();
        assert_eq!(response.headers()[CONTENT_TYPE], content_type, "{name}");
    }
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn with_env_cannot_turn_escaping_off_for_html_responses() {
    let fixture = Fixture::new(&[("page.html", "{{ value }}")]);
    let plugin = TemplatesPlugin::new().with_env(|env: &mut Environment<'static>| {
        env.set_auto_escape_callback(|_| AutoEscape::None);
    });
    let mut running = fixture.harness().plugin(plugin).boot().await.unwrap();
    let rendered = running
        .app()
        .render_template("page.html", json!({ "value": PAYLOAD }))
        .unwrap();
    assert_eq!(rendered.body(), ESCAPED);
    assert_eq!(rendered.content_type(), HTML);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn with_env_registers_filters_and_globals() {
    let fixture = Fixture::new(&[("greet.html", "{{ site }}: {{ name | shout }}")]);
    let plugin = TemplatesPlugin::new().with_env(|env: &mut Environment<'static>| {
        env.add_filter("shout", |value: String| value.to_uppercase());
        env.add_global("site", "kxed");
    });
    let mut running = fixture.harness().plugin(plugin).boot().await.unwrap();
    let templates = running.require_state::<Templates>().unwrap();
    let html = templates
        .render("greet.html", json!({ "name": "ada" }))
        .unwrap();
    assert_eq!(html.body(), "kxed: ADA");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn rendering_accepts_borrowed_serde_contexts() {
    #[derive(serde::Serialize)]
    struct Context<'a> {
        name: &'a str,
        values: Vec<u32>,
    }

    let fixture = Fixture::new(&[("page.html", "{{ name }}: {{ values | join(',') }}")]);
    let mut running = fixture
        .harness()
        .plugin(TemplatesPlugin::new())
        .boot()
        .await
        .unwrap();
    let templates = running.require_state::<Templates>().unwrap();
    let context = Context {
        name: "Ada",
        values: vec![1, 2],
    };
    assert_eq!(
        templates.render("page.html", &context).unwrap().body(),
        "Ada: 1,2"
    );
    assert_eq!(
        templates.render("page.html", &context).unwrap().body(),
        "Ada: 1,2"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn without_autoreload_compiled_templates_are_kept() {
    let fixture = Fixture::new(&[("page.html", "v1")]);
    let mut running = fixture
        .harness()
        .plugin(TemplatesPlugin::new())
        .boot()
        .await
        .unwrap();
    let templates = running.require_state::<Templates>().unwrap();
    assert_eq!(templates.render("page.html", ()).unwrap().body(), "v1");
    fixture.write("page.html", "v2");
    assert_eq!(templates.render("page.html", ()).unwrap().body(), "v1");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn names_outside_the_directory_are_not_loaded() {
    let fixture = Fixture::new(&[("page.html", "inside")]);
    std::fs::write(fixture.root.path().join("secret.html"), "outside").unwrap();
    let mut running = fixture
        .harness()
        .plugin(TemplatesPlugin::new())
        .boot()
        .await
        .unwrap();
    let templates = running.require_state::<Templates>().unwrap();
    let outside = fixture.root.path().join("secret.html");
    for name in [
        "../secret.html",
        "./../secret.html",
        outside.to_str().unwrap(),
    ] {
        let error = templates.render(name, ()).unwrap_err();
        assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR, "{name}");
    }
    assert_eq!(templates.render("page.html", ()).unwrap().body(), "inside");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn missing_broken_and_failing_templates_are_internal_errors() {
    let fixture = Fixture::new(&[
        ("broken.html", "{{ unclosed"),
        ("failing.html", "{% include \"absent.html\" %}"),
        ("page.html", "fine"),
    ]);
    let mut running = fixture
        .harness()
        .plugin(TemplatesPlugin::new())
        .boot()
        .await
        .unwrap();
    let templates = running.require_state::<Templates>().unwrap();
    for name in ["absent.html", "broken.html", "failing.html"] {
        let error = templates.render(name, ()).unwrap_err();
        assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR, "{name}");
        assert_eq!(error.class(), FailureClass::Settled, "{name}");
        assert!(!error.may_have_executed(), "{name}");
    }
    assert_eq!(templates.render("page.html", ()).unwrap().body(), "fine");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn rendering_without_the_plugin_is_an_internal_error() {
    let mut running = kxed_core::testing::PluginHarness::new()
        .boot()
        .await
        .unwrap();
    let error = running.app().render_template("page.html", ()).unwrap_err();
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.code(), Some("state_not_registered"));
    running.shutdown().await.unwrap();
}
