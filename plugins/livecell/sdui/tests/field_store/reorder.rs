use super::support::*;
use kxed_livecell_sdui::*;
use kxed_livecell_sdui::{FIELD_ADD, FIELD_REORDER};
use serde_json::json;

#[tokio::test]
async fn repeater_reorder_moves_values_and_stable_keys() {
    let runtime = LivecellRuntime::default();
    runtime.page("/owned", || OwnedFields).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/owned", None, viewer.clone()).await.unwrap();
    let first = runtime
        .handle(
            call(&mounted, "add-1", FIELD_ADD, vec![json!("members")]),
            &viewer,
        )
        .await
        .unwrap();
    let second = runtime
        .handle(
            follow(&mounted, &first, "add-2", FIELD_ADD, vec![json!("members")]),
            &viewer,
        )
        .await
        .unwrap();
    let alice = runtime
        .handle(
            update(
                &mounted,
                &second,
                "email-1",
                "field:members.0.email",
                json!("alice@x.test"),
            ),
            &viewer,
        )
        .await
        .unwrap();
    let bob = runtime
        .handle(
            update(
                &mounted,
                &alice,
                "email-2",
                "field:members.1.email",
                json!("bob@x.test"),
            ),
            &viewer,
        )
        .await
        .unwrap();
    let before = morph_html(&bob);
    assert!(
        before.find("value=\"alice@x.test\"").unwrap()
            < before.find("value=\"bob@x.test\"").unwrap()
    );
    assert!(
        before.find("repeater:members:1").unwrap() < before.find("repeater:members:2").unwrap()
    );

    let reordered = runtime
        .handle(
            follow(
                &mounted,
                &bob,
                "reorder-1",
                FIELD_REORDER,
                vec![json!("members"), json!(1), json!(-1)],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(reordered.error.is_none());
    let after = morph_html(&reordered);
    assert!(
        after.find("value=\"bob@x.test\"").unwrap() < after.find("value=\"alice@x.test\"").unwrap()
    );
    assert!(after.find("repeater:members:2").unwrap() < after.find("repeater:members:1").unwrap());
    assert!(after.contains("name=\"members.0.email\""));
    assert!(after.contains("name=\"members.1.email\""));
}
