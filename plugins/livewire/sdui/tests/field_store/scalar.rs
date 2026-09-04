use super::support::*;
use kxed_livewire_sdui::*;
use kxed_livewire_sdui::{FIELD_ADD, FIELD_REMOVE};
use serde_json::json;

#[tokio::test]
async fn scalar_and_collection_fields_keep_store_values_after_morph() {
    let runtime = LivewireRuntime::default();
    runtime.page("/owned", || OwnedFields).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/owned", None, viewer.clone()).await.unwrap();

    let volume = runtime
        .handle(
            patch(&mounted, 0, "vol", "field:volume", json!("42")),
            &viewer,
        )
        .await
        .unwrap();
    assert!(morph_html(&volume).contains("value=\"42\""));
    let agree = runtime
        .handle(
            patch(
                &mounted,
                volume.revision,
                "agree",
                "field:agree",
                json!(true),
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(morph_html(&agree).contains("name=\"agree\""));
    assert!(morph_html(&agree).contains(" checked"));
    let enabled = runtime
        .handle(
            patch(
                &mounted,
                agree.revision,
                "enabled",
                "field:enabled",
                json!(true),
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(morph_html(&enabled).contains("role=\"switch\""));
    assert!(morph_html(&enabled).contains(" checked"));
    let choice = runtime
        .handle(
            patch(
                &mounted,
                enabled.revision,
                "choice",
                "field:choice",
                json!("b"),
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(morph_html(&choice).contains("value=\"b\""));
    assert!(morph_html(&choice).contains(" checked"));

    let headers = runtime
        .handle(
            follow(&mounted, &choice, "kv-1", FIELD_ADD, vec![json!("headers")]),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&headers);
    assert!(html.contains("key-value:headers:1"));
    assert!(!html.contains("name=\"headers[0][key]\"") || !html.contains("value=\"1\""));
    let named = runtime
        .handle(
            patch(
                &mounted,
                headers.revision,
                "hk",
                "field:headers.0.key",
                json!("accept"),
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(morph_html(&named).contains("value=\"accept\""));
    assert!(morph_html(&named).contains("key-value:headers:1"));

    let tagged = runtime
        .handle(
            patch(
                &mounted,
                named.revision,
                "tags",
                "field:tags",
                json!(["rust", "alpine"]),
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(morph_html(&tagged).contains(">rust<"));
    assert!(morph_html(&tagged).contains(">alpine<"));
    let removed = runtime
        .handle(
            follow(
                &mounted,
                &tagged,
                "tag-rm",
                FIELD_REMOVE,
                vec![json!("tags"), json!(0)],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(!morph_html(&removed).contains(">rust<"));
    assert!(morph_html(&removed).contains(">alpine<"));

    let block = runtime
        .handle(
            follow(
                &mounted,
                &removed,
                "block-1",
                FIELD_ADD,
                vec![json!("content"), json!("hero")],
            ),
            &viewer,
        )
        .await
        .unwrap();
    let headline = runtime
        .handle(
            patch(
                &mounted,
                block.revision,
                "hd",
                "field:content.0.headline",
                json!("Hello"),
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(morph_html(&headline).contains("value=\"Hello\""));
}
