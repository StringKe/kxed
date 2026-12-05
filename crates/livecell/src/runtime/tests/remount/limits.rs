use super::super::warnings::WarnCount;
use super::super::*;
use super::support::*;
use serde_json::json;
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn remount_skips_snapshot_entries_over_the_field_store_budget_and_restores_the_rest() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_field_store_bytes: 64,
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime.set_recovery_enabled(true);
    let reasons = Arc::new(Mutex::new(Vec::new()));
    runtime
        .page("/form", move || FormPage {
            reasons: reasons.clone(),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let oversize = "x".repeat(200);
    let message = remount_message(
        "dead-page-token",
        0,
        "r1",
        "/form",
        vec![
            field_update("field:name", json!("restored")),
            field_update("field:note", json!(oversize)),
            field_update("field:extra", json!("kept")),
        ],
    );
    let remounted = runtime
        .remount(message.clone(), &viewer, None)
        .await
        .expect("an oversize snapshot entry must not fail the whole remount");
    assert_eq!(remounted.restored, 2);
    let html = morph_html(&remounted.response);
    assert!(html.contains("\"name\":\"restored\""));
    assert!(html.contains("\"extra\":\"kept\""));
    assert!(!html.contains(&oversize));
    let pages = runtime.inner.pages.read().unwrap().clone();
    assert_eq!(pages.len(), 1);
    let state = pages[&remounted.response.page].lock().await;
    assert!(state.store_bytes <= 64);
    assert!(state.field_store.get("note").is_none());
    drop(state);

    // 浏览器重发同一份快照时拿到同一产物，不再新建 page。
    let replayed = runtime.remount(message, &viewer, None).await.unwrap();
    assert_eq!(replayed.response.page, remounted.response.page);
    assert_eq!(replayed.restored, 2);
}

#[tokio::test]
async fn snapshot_entry_warnings_are_merged_into_one_per_window() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_field_store_bytes: 64,
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime.set_recovery_enabled(true);
    let reasons = Arc::new(Mutex::new(Vec::new()));
    runtime
        .page("/form", move || FormPage {
            reasons: reasons.clone(),
        })
        .unwrap();
    let oversize = "x".repeat(200);
    let message = remount_message(
        "dead-page-token",
        0,
        "r1",
        "/form",
        ["field:a", "field:b", "field:c"]
            .into_iter()
            .map(|path| field_update(path, json!(oversize)))
            .collect(),
    );
    let warnings = WarnCount::default();
    let guard = tracing::subscriber::set_default(warnings.clone());
    kxed_core::testing::pin_callsite_interest();
    let remounted = runtime
        .remount(message, &Viewer::anonymous(), None)
        .await
        .unwrap();
    drop(guard);
    assert_eq!(remounted.restored, 0);
    assert_eq!(warnings.count(), 1);
}

#[tokio::test]
async fn remount_skips_snapshot_entries_over_the_path_limits_and_restores_the_rest() {
    let runtime = form_runtime(Arc::new(Mutex::new(Vec::new())));
    let viewer = Viewer::anonymous();
    let past_last_item = format!("field:grid.{}", crate::MAX_FIELD_INDEX + 1);
    let too_deep = format!(
        "field:{}",
        vec!["deep"; crate::MAX_FIELD_PATH_SEGMENTS + 1].join(".")
    );
    let message = remount_message(
        "dead-page-token",
        0,
        "r1",
        "/form",
        vec![
            field_update("field:name", json!("restored")),
            field_update(&past_last_item, json!("item")),
            field_update(&too_deep, json!("nested")),
            field_update("field:extra", json!("kept")),
        ],
    );
    let remounted = runtime
        .remount(message, &viewer, None)
        .await
        .expect("a snapshot entry over the path limits must not fail the whole remount");
    assert_eq!(remounted.restored, 2);
    let html = morph_html(&remounted.response);
    assert!(html.contains("\"name\":\"restored\""));
    assert!(html.contains("\"extra\":\"kept\""));
    let pages = runtime.inner.pages.read().unwrap().clone();
    let state = pages[&remounted.response.page].lock().await;
    assert!(state.field_store.get("grid").is_none());
    assert!(state.field_store.get("deep").is_none());
}
