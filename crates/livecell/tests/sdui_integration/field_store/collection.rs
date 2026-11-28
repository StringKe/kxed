use super::support::*;
use kxed_livecell::sdui::*;
use kxed_livecell::sdui::{FIELD_ADD, FIELD_NEXT, FIELD_SELECT};
use serde_json::json;

#[tokio::test]
async fn collection_select_and_wizard_persist_across_render_event_render() {
    let runtime = LivecellRuntime::default();
    runtime.page("/owned", || OwnedFields).unwrap();
    let mut page = runtime.test("/owned", Viewer::anonymous()).await.unwrap();
    page.assert_see("data-livecell-click=\"$field.add\"")
        .assert_see("data-livecell-click=\"$field.select\"")
        .assert_see("data-livecell-wizard=\"onboarding\"")
        .assert_see("name=\"name\"")
        .assert_dont_see("name=\"role\"");

    let added = page.call(FIELD_ADD, [json!("members")]).await.unwrap();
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

    let added_headers = page.call(FIELD_ADD, [json!("headers")]).await.unwrap();
    let html = morph_html(added_headers);
    assert!(html.contains("data-livecell-model=\"field:headers.@1.key\""));

    let added_content = page
        .call(FIELD_ADD, [json!("content"), json!("hero")])
        .await
        .unwrap();
    let html = morph_html(added_content);
    assert!(html.contains("data-builder-type=\"hero\""));
    assert!(html.contains("data-livecell-model=\"field:content.@1.headline\""));

    let selected = page
        .call(FIELD_SELECT, [json!("status"), json!("open")])
        .await
        .unwrap();
    let html = morph_html(selected);
    assert!(html.contains("aria-selected=\"true\""));
    assert!(
        html.contains("data-livecell-params=\"[&quot;status&quot;,&quot;open&quot;]\"")
            || html.contains("value=\"open\"")
    );

    let stepped = page.call(FIELD_NEXT, [json!("onboarding")]).await.unwrap();
    let html = morph_html(stepped);
    assert!(html.contains("name=\"role\""));
    assert!(!html.contains("name=\"name\"") || html.matches("name=\"name\"").count() == 0);
}
