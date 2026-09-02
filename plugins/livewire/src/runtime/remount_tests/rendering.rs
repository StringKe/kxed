use super::super::*;
use super::support::*;
use crate::{ClientKind, MountReason};
use serde_json::json;
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn recovery_off_keeps_every_recovery_marker_out_of_the_output() {
    let runtime = LivewireRuntime::default();
    let reasons = Arc::new(Mutex::new(Vec::new()));
    runtime
        .page("/form", move || FormPage {
            reasons: reasons.clone(),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    let html = mounted.html.as_str();
    assert!(!html.contains("data-livewire-store"));
    assert!(!html.contains("data-livewire-restore"));
    assert!(!html.contains("data-livewire-value=\"array\""));

    let event = crate::ClientMessage {
        version: crate::PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        csrf: mounted.csrf.clone(),
        revision: 0,
        event_id: "e1".to_string(),
        kind: ClientKind::Event,
        target: "field:name".to_string(),
        payload: json!({"value": "alice"}),
        updates: vec![field_update("field:name", json!("alice"))],
        calls: Vec::new(),
    };
    let response = runtime.handle(event, &viewer).await.unwrap();
    assert!(!morph_html(&response).contains("data-livewire-store"));
    assert!(!morph_html(&response).contains("data-livewire-restore"));

    // 死 page 的两条入口保持既有语义：connect 404、remount kind 不被服务。
    runtime.drop_page(&mounted.page).await.unwrap();
    let error = runtime
        .remount(
            remount_message(&mounted.page, 0, "r1", "/form", Vec::new()),
            &viewer,
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(error, RuntimeError::UnsupportedKind);
    let dead = remount_message(&mounted.page, 0, "c1", "/form", Vec::new());
    let dead = crate::ClientMessage {
        kind: ClientKind::Connect,
        target: "connect".to_string(),
        ..dead
    };
    assert_eq!(
        runtime.connect(dead, &viewer).await.unwrap_err(),
        RuntimeError::PageNotFound
    );
}

#[tokio::test]
async fn recovery_on_renders_store_snapshot_restore_markers_and_combobox_shape() {
    let runtime = form_runtime(Arc::new(Mutex::new(Vec::new())));
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    let html = mounted.html.as_str();
    assert!(html.contains("data-livewire-restore=\"field:name\""));
    assert!(html.contains("data-livewire-restore=\"field:note\""));
    assert!(html.contains("data-livewire-value=\"array\""));
    // file input 的 value 是文件名，没有恢复价值，restore 标记必须缺席。
    assert!(!html.contains("data-livewire-restore=\"field:attachment\""));
    // mount 时 field_store 为空对象：store 块只在有客户端写入后才出现。
    assert!(!html.contains("data-livewire-store"));

    let event = crate::ClientMessage {
        version: crate::PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        csrf: mounted.csrf.clone(),
        revision: 0,
        event_id: "e1".to_string(),
        kind: ClientKind::Event,
        target: "field:name".to_string(),
        payload: json!({"value": "alice"}),
        updates: vec![field_update("field:name", json!("alice"))],
        calls: Vec::new(),
    };
    let response = runtime.handle(event, &viewer).await.unwrap();
    let html = morph_html(&response);
    assert!(html.contains(STORE_SCRIPT));
    assert!(html.contains("\"name\":\"alice\""));
    // field_store 的唯一写入点是客户端 update：从未写过的字段不进快照。
    assert!(!html.contains("\"note\":"));
}

#[tokio::test]
async fn oversized_store_snapshot_is_omitted_and_marked_truncated() {
    let runtime = LivewireRuntime::try_new(crate::LivewireLimits {
        max_store_bytes: 64,
        ..crate::LivewireLimits::default()
    })
    .unwrap();
    runtime.recovery(true);
    runtime
        .page("/form", || FormPage {
            reasons: Arc::new(Mutex::new(Vec::new())),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    let event = crate::ClientMessage {
        version: crate::PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        csrf: mounted.csrf.clone(),
        revision: 0,
        event_id: "e1".to_string(),
        kind: ClientKind::Event,
        target: "update".to_string(),
        payload: json!({"value": "x"}),
        updates: vec![field_update("field:name", json!("a".repeat(128)))],
        calls: Vec::new(),
    };
    let response = runtime.handle(event, &viewer).await.unwrap();
    let html = morph_html(&response);
    assert!(html.contains("data-livewire-store-truncated=\"1\""));
    assert!(!html.contains("data-livewire-store "));
}

#[tokio::test]
async fn mount_reasons_distinguish_initial_navigate_and_remount() {
    let reasons = Arc::new(Mutex::new(Vec::new()));
    let runtime = form_runtime(reasons.clone());
    let viewer = Viewer::anonymous();
    let first = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    let next_reasons = reasons.clone();
    runtime
        .page("/next", move || FormPage {
            reasons: next_reasons.clone(),
        })
        .unwrap();
    let navigate = crate::ClientMessage {
        version: crate::PROTOCOL_VERSION,
        connection: first.connection.clone(),
        page: first.page.clone(),
        csrf: first.csrf.clone(),
        revision: 0,
        event_id: "n1".to_string(),
        kind: ClientKind::Navigate,
        target: "/next".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: Vec::new(),
    };
    runtime.handle(navigate, &viewer).await.unwrap();
    let dead = first.page.clone();
    let remounted = runtime
        .remount(
            remount_message(&dead, 0, "r1", "/form", Vec::new()),
            &viewer,
            None,
        )
        .await
        .unwrap();
    assert_ne!(remounted.response.page, dead);
    let recorded = reasons.lock().unwrap().clone();
    assert_eq!(
        recorded,
        vec![
            MountReason::Initial,
            MountReason::Navigate,
            MountReason::Remount
        ]
    );
    assert_eq!(remounted.restored, 0);
}
