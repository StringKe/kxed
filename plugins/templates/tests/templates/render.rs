use crate::support::Fixture;
use kxed_core::StatusCode;
use kxed_plugin_templates::minijinja::Environment;
use kxed_plugin_templates::{AppCtxTemplates, Templates, TemplatesPlugin};
use serde_json::json;

const PAYLOAD: &str = "<script>alert(\"x\")</script>";

#[tokio::test]
async fn html_and_xml_are_escaped_and_other_extensions_are_not() {
    let fixture = Fixture::new(&[
        ("page.html", "<p>{{ value }}</p>"),
        ("feed.xml", "<item>{{ value }}</item>"),
        ("note.txt", "{{ value }}"),
    ]);
    let mut running = fixture
        .harness()
        .plugin(TemplatesPlugin::new())
        .boot()
        .await
        .unwrap();
    let context = json!({ "value": PAYLOAD });
    let page = running
        .app()
        .render_template("page.html", &context)
        .unwrap();
    assert_eq!(
        page.0,
        "<p>&lt;script&gt;alert(&quot;x&quot;)&lt;&#x2f;script&gt;</p>"
    );
    let feed = running.app().render_template("feed.xml", &context).unwrap();
    assert!(!feed.0.contains("<script>"), "{}", feed.0);
    let note = running.app().render_template("note.txt", &context).unwrap();
    assert_eq!(note.0, PAYLOAD);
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
    assert_eq!(html.0, "kxed: ADA");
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
    assert_eq!(templates.render("page.html", ()).unwrap().0, "v1");
    fixture.write("page.html", "v2");
    assert_eq!(templates.render("page.html", ()).unwrap().0, "v1");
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
    assert_eq!(templates.render("page.html", ()).unwrap().0, "inside");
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
    running.shutdown().await.unwrap();
}
