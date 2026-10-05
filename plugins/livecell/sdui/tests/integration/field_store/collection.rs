use super::support::*;
use kxed_livecell_sdui::*;
use kxed_livecell_sdui::{FIELD_ADD, FIELD_NEXT, FIELD_SELECT};
use serde_json::json;

#[tokio::test]
async fn collection_select_and_wizard_persist_across_render_event_render() {
    let runtime = LivecellRuntime::default();
    runtime.page("/owned", || OwnedFields).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/owned", None, viewer.clone()).await.unwrap();
    assert!(mounted
        .html
        .__rendered()
        .contains("data-livecell-click=\"$field.add\""));
    assert!(mounted
        .html
        .__rendered()
        .contains("data-livecell-click=\"$field.select\""));
    assert!(mounted
        .html
        .__rendered()
        .contains("data-livecell-wizard=\"onboarding\""));
    assert!(mounted.html.__rendered().contains("name=\"name\""));
    assert!(!mounted.html.__rendered().contains("name=\"role\""));

    let mut add = call(&mounted, "add-1", FIELD_ADD, vec![json!("members")]);
    add.revision = 0;
    let added = runtime.handle(add, &viewer).await.unwrap();
    assert!(added.error.is_none());
    let html = added
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .unwrap();
    assert!(html.contains("name=\"members.0.email\""));
    assert!(html.contains("data-livecell-model=\"field:members.@1.email\""));

    let mut headers = call(&mounted, "headers-1", FIELD_ADD, vec![json!("headers")]);
    headers.revision = added.revision;
    headers.connection = mounted.connection.clone();
    headers.page = mounted.page.clone();
    headers.csrf = mounted.csrf.clone();
    let added_headers = runtime.handle(headers, &viewer).await.unwrap();
    let html = added_headers
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .unwrap();
    assert!(html.contains("data-livecell-model=\"field:headers.@1.key\""));

    let mut content = call(
        &mounted,
        "content-1",
        FIELD_ADD,
        vec![json!("content"), json!("hero")],
    );
    content.revision = added_headers.revision;
    content.connection = mounted.connection.clone();
    content.page = mounted.page.clone();
    content.csrf = mounted.csrf.clone();
    let added_content = runtime.handle(content, &viewer).await.unwrap();
    let html = added_content
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .unwrap();
    assert!(html.contains("data-builder-type=\"hero\""));
    assert!(html.contains("data-livecell-model=\"field:content.@1.headline\""));

    let mut select = call(
        &mounted,
        "select-1",
        FIELD_SELECT,
        vec![json!("status"), json!("open")],
    );
    select.revision = added_content.revision;
    select.connection = mounted.connection.clone();
    select.page = mounted.page.clone();
    select.csrf = mounted.csrf.clone();
    let selected = runtime.handle(select, &viewer).await.unwrap();
    let html = selected
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .unwrap();
    assert!(html.contains("aria-selected=\"true\""));
    assert!(
        html.contains("data-livecell-params=\"[&quot;status&quot;,&quot;open&quot;]\"")
            || html.contains("value=\"open\"")
    );

    let mut next = call(&mounted, "next-1", FIELD_NEXT, vec![json!("onboarding")]);
    next.revision = selected.revision;
    next.connection = mounted.connection.clone();
    next.page = mounted.page.clone();
    next.csrf = mounted.csrf.clone();
    let stepped = runtime.handle(next, &viewer).await.unwrap();
    let html = stepped
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .unwrap();
    assert!(html.contains("name=\"role\""));
    assert!(!html.contains("name=\"name\"") || html.matches("name=\"name\"").count() == 0);
}
