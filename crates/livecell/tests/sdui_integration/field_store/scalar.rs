use super::support::*;
use kxed_livecell::sdui::*;
use kxed_livecell::sdui::{FIELD_ADD, FIELD_REMOVE};
use serde_json::json;

#[tokio::test]
async fn scalar_and_collection_fields_keep_store_values_after_morph() {
    let runtime = LivecellRuntime::default();
    runtime.page("/owned", || OwnedFields).unwrap();
    let mut page = runtime.test("/owned", Viewer::anonymous()).await.unwrap();

    page.set("field:volume", "42").sync().await.unwrap();
    assert!(page.html().contains("value=\"42\""));
    page.set("field:agree", true).sync().await.unwrap();
    assert!(page.html().contains("name=\"agree\""));
    assert!(page.html().contains(" checked"));
    page.set("field:enabled", true).sync().await.unwrap();
    assert!(page.html().contains("role=\"switch\""));
    assert!(page.html().contains(" checked"));
    page.set("field:choice", "b").sync().await.unwrap();
    assert!(page.html().contains("value=\"b\""));
    assert!(page.html().contains(" checked"));

    page.call(FIELD_ADD, [json!("headers")]).await.unwrap();
    let html = page.html();
    assert!(html.contains("key-value:headers:1"));
    assert!(!html.contains("name=\"headers[0][key]\"") || !html.contains("value=\"1\""));
    page.set("field:headers.0.key", "accept")
        .sync()
        .await
        .unwrap();
    assert!(page.html().contains("value=\"accept\""));
    assert!(page.html().contains("key-value:headers:1"));

    page.set("field:tags", ["rust", "alpine"])
        .sync()
        .await
        .unwrap();
    assert!(page.html().contains(">rust<"));
    assert!(page.html().contains(">alpine<"));
    page.call(FIELD_REMOVE, [json!("tags"), json!(0)])
        .await
        .unwrap();
    assert!(!page.html().contains(">rust<"));
    assert!(page.html().contains(">alpine<"));

    page.call(FIELD_ADD, [json!("content"), json!("hero")])
        .await
        .unwrap();
    page.set("field:content.0.headline", "Hello")
        .sync()
        .await
        .unwrap();
    assert!(page.html().contains("value=\"Hello\""));
}
