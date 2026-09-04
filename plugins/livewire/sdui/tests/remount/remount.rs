use super::support::*;
use kxed_livewire_sdui::*;
use serde_json::json;
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn remount_rebuilds_the_page_with_restored_form_state() {
    let runtime = form_runtime(Arc::new(Mutex::new(Vec::new())));
    let viewer = Viewer::anonymous();
    let dead = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    runtime
        .handle(write(&dead, 0, "name", "alice"), &viewer)
        .await
        .unwrap();

    let remounted = runtime
        .remount(
            remount_message(
                &dead.page,
                3,
                "r1",
                "/form?reply=1",
                vec![
                    field_update("field:name", json!("restored")),
                    field_update("field:note", json!("typed")),
                ],
            ),
            &viewer,
            Some(&dead.session),
        )
        .await
        .unwrap();
    assert_eq!(remounted.restored, 2);
    let html = morph_html(&remounted.response);
    // 重挂后的 DOM 由 schema 层字段重新渲染，回传的脏值必须回到控件本身。
    assert!(html.contains(STORE_SCRIPT));
    assert!(html.contains("\"name\":\"restored\""));
    assert!(html.contains("\"note\":\"typed\""));
    assert!(html.contains("value=\"restored\""));
}
