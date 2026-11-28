use super::support::*;
use kxed_livecell::sdui::*;
use kxed_livecell::sdui::{FIELD_ADD, FIELD_REORDER};
use serde_json::json;

#[tokio::test]
async fn repeater_reorder_moves_values_and_stable_keys() {
    let runtime = LivecellRuntime::default();
    runtime.page("/owned", || OwnedFields).unwrap();
    let mut page = runtime.test("/owned", Viewer::anonymous()).await.unwrap();
    page.call(FIELD_ADD, [json!("members")]).await.unwrap();
    page.call(FIELD_ADD, [json!("members")]).await.unwrap();
    page.set("field:members.0.email", "alice@x.test")
        .sync()
        .await
        .unwrap();
    let bob = page
        .set("field:members.1.email", "bob@x.test")
        .sync()
        .await
        .unwrap();
    let before = morph_html(bob);
    assert!(
        before.find("value=\"alice@x.test\"").unwrap()
            < before.find("value=\"bob@x.test\"").unwrap()
    );
    assert!(
        before.find("repeater:members:1").unwrap() < before.find("repeater:members:2").unwrap()
    );

    let reordered = page
        .call(FIELD_REORDER, [json!("members"), json!(1), json!(-1)])
        .await
        .unwrap();
    assert!(reordered.error.is_none());
    let after = morph_html(reordered);
    assert!(
        after.find("value=\"bob@x.test\"").unwrap() < after.find("value=\"alice@x.test\"").unwrap()
    );
    assert!(after.find("repeater:members:2").unwrap() < after.find("repeater:members:1").unwrap());
    assert!(after.contains("name=\"members.0.email\""));
    assert!(after.contains("name=\"members.1.email\""));
}
