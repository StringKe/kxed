use super::support::*;
use kxed_livecell::sdui::*;
use kxed_livecell::sdui::{FIELD_ADD, FIELD_REMOVE};
use serde_json::json;

#[tokio::test]
async fn scalar_and_collection_fields_keep_store_values_after_morph() {
    let runtime = LivecellRuntime::default();
    runtime.page("/owned", || OwnedFields).unwrap();
    let mut page = runtime.test("/owned", Viewer::anonymous()).await.unwrap();

    let volume = page.set("field:volume", "42").sync().await.unwrap();
    assert!(morph_html(volume).contains("value=\"42\""));
    let agree = page.set("field:agree", true).sync().await.unwrap();
    assert!(morph_html(agree).contains("name=\"agree\""));
    assert!(morph_html(agree).contains(" checked"));
    let enabled = page.set("field:enabled", true).sync().await.unwrap();
    assert!(morph_html(enabled).contains("role=\"switch\""));
    assert!(morph_html(enabled).contains(" checked"));
    let choice = page.set("field:choice", "b").sync().await.unwrap();
    assert!(morph_html(choice).contains("value=\"b\""));
    assert!(morph_html(choice).contains(" checked"));

    let headers = page.call(FIELD_ADD, [json!("headers")]).await.unwrap();
    let html = morph_html(headers);
    assert!(html.contains("key-value:headers:1"));
    assert!(!html.contains("name=\"headers[0][key]\"") || !html.contains("value=\"1\""));
    let named = page
        .set("field:headers.0.key", "accept")
        .sync()
        .await
        .unwrap();
    assert!(morph_html(named).contains("value=\"accept\""));
    assert!(morph_html(named).contains("key-value:headers:1"));

    let tagged = page
        .set("field:tags", ["rust", "alpine"])
        .sync()
        .await
        .unwrap();
    assert!(morph_html(tagged).contains(">rust<"));
    assert!(morph_html(tagged).contains(">alpine<"));
    let removed = page
        .call(FIELD_REMOVE, [json!("tags"), json!(0)])
        .await
        .unwrap();
    assert!(!morph_html(removed).contains(">rust<"));
    assert!(morph_html(removed).contains(">alpine<"));

    page.call(FIELD_ADD, [json!("content"), json!("hero")])
        .await
        .unwrap();
    let headline = page
        .set("field:content.0.headline", "Hello")
        .sync()
        .await
        .unwrap();
    assert!(morph_html(headline).contains("value=\"Hello\""));
}
