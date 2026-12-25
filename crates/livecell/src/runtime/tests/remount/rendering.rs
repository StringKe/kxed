use super::super::*;
use super::support::*;
use crate::{ClientKind, MountReason};
use serde_json::json;
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn recovery_off_keeps_the_store_snapshot_out_of_the_output() {
    let runtime = LivecellRuntime::default();
    let reasons = Arc::new(Mutex::new(Vec::new()));
    runtime
        .page("/form", move || FormPage {
            reasons: reasons.clone(),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    let html = mounted.html.as_str();
    assert!(!html.contains("data-livecell-store"));

    let event = crate::ClientMessage {
        version: crate::PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: 0,
        event_id: "e1".to_string(),
        kind: ClientKind::Event,
        target: "field:name".to_string(),
        payload: json!({"value": "alice"}),
        updates: vec![field_update("field:name", json!("alice"))],
        calls: Vec::new(),
        last_applied_seq: None,
    };
    let response = runtime.handle(event, &viewer).await.unwrap();
    assert!(!morph_html(&response).contains("data-livecell-store"));

    // recovery 关闭时死 page 的两条入口：connect 404、remount kind 不被服务。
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
async fn recovery_on_renders_the_store_snapshot_only_after_a_client_write() {
    let runtime = form_runtime(Arc::new(Mutex::new(Vec::new())));
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    // mount 时 field_store 为空对象：store 块只在有客户端写入后才出现。
    assert!(!mounted.html.as_str().contains("data-livecell-store"));

    let event = crate::ClientMessage {
        version: crate::PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: 0,
        event_id: "e1".to_string(),
        kind: ClientKind::Event,
        target: "field:name".to_string(),
        payload: json!({"value": "alice"}),
        updates: vec![field_update("field:name", json!("alice"))],
        calls: Vec::new(),
        last_applied_seq: None,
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
    let runtime = LivecellRuntime::default();
    runtime.set_host_limits(64, 256).unwrap();
    runtime.set_recovery_enabled(true);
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
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: 0,
        event_id: "e1".to_string(),
        kind: ClientKind::Event,
        target: "update".to_string(),
        payload: json!({"value": "x"}),
        updates: vec![field_update("field:name", json!("a".repeat(128)))],
        calls: Vec::new(),
        last_applied_seq: None,
    };
    let response = runtime.handle(event, &viewer).await.unwrap();
    let html = morph_html(&response);
    assert!(html.contains("data-livecell-store-truncated=\"1\""));
    assert!(!html.contains("data-livecell-store "));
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
        guard: None,
        csrf: first.csrf.clone(),
        revision: 0,
        event_id: "n1".to_string(),
        kind: ClientKind::Navigate,
        target: "/next".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: Vec::new(),
        last_applied_seq: None,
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

fn write(mounted: &MountedPage, revision: u64, path: &str, value: &str) -> crate::ClientMessage {
    crate::ClientMessage {
        version: crate::PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision,
        event_id: format!("e{revision}-{path}"),
        kind: ClientKind::Event,
        target: format!("field:{path}"),
        payload: json!({"value": value}),
        updates: vec![field_update(&format!("field:{path}"), json!(value))],
        calls: Vec::new(),
        last_applied_seq: None,
    }
}

#[tokio::test]
async fn paths_marked_sensitive_during_render_stay_out_of_the_store_snapshot() {
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_enabled(true);
    runtime.page("/secrets", || SecretPage).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/secrets", None, viewer.clone())
        .await
        .unwrap();

    runtime
        .handle(write(&mounted, 0, "name", "alice"), &viewer)
        .await
        .unwrap();
    let response = runtime
        .handle(write(&mounted, 1, "password", "hunter2"), &viewer)
        .await
        .unwrap();
    // 敏感路径仍然写进 field_store，被剥掉的是会持久化并在重挂时回传的 store 快照。
    let html = morph_html(&response);
    let snapshot = html.split_once(STORE_SCRIPT).expect("store snapshot").1;
    let snapshot = snapshot
        .split_once("</script>")
        .expect("store snapshot end")
        .0;
    assert_eq!(snapshot, "{\"name\":\"alice\"}");
}

#[tokio::test]
async fn host_limits_replace_the_default_store_budget() {
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_enabled(true);
    runtime
        .page("/form", || FormPage {
            reasons: Arc::new(Mutex::new(Vec::new())),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    let bulk = "a".repeat(128);
    let baseline = runtime
        .handle(write(&mounted, 0, "name", &bulk), &viewer)
        .await
        .unwrap();
    assert!(morph_html(&baseline).contains(STORE_SCRIPT));

    // 同一份 field_store 在注入更小的 max_store_bytes 之后必须改挂截断标记。
    assert!(runtime.set_host_limits(0, 256).is_err());
    assert!(runtime.set_host_limits(64, 0).is_err());
    runtime.set_host_limits(64, 256).unwrap();
    let bounded = runtime
        .handle(write(&mounted, 1, "name", &bulk), &viewer)
        .await
        .unwrap();
    assert!(morph_html(&bounded).contains("data-livecell-store-truncated=\"1\""));
}

#[tokio::test]
async fn an_oversized_snapshot_drops_long_fields_before_giving_up() {
    struct Article;
    impl LiveComponent for Article {
        async fn event(
            &mut self,
            _event: ComponentEvent,
            _ctx: &mut EventCtx<'_>,
        ) -> crate::LiveResult {
            Ok(())
        }

        fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
            crate::store::rendered::long_value("rows.0.body", 4096);
            crate::PreEscaped("<form></form>")
        }
    }

    let runtime = LivecellRuntime::default();
    runtime.set_host_limits(256, 256).unwrap();
    runtime.set_recovery_enabled(true);
    runtime.page("/article", || Article).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/article", None, viewer.clone())
        .await
        .unwrap();
    let body = "b".repeat(512);
    runtime
        .handle(write(&mounted, 0, "title", "kept"), &viewer)
        .await
        .unwrap();
    let response = runtime
        .handle(write(&mounted, 1, "rows.0.body", &body), &viewer)
        .await
        .unwrap();
    let html = morph_html(&response);
    let snapshot = html.split_once(STORE_SCRIPT).expect("store snapshot").1;
    let snapshot = snapshot
        .split_once("</script>")
        .expect("store snapshot end")
        .0;
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(snapshot).expect("valid snapshot json"),
        serde_json::json!({"rows": [{}], "title": "kept"})
    );
    assert!(html.contains("data-livecell-store-truncated=\"1\""));

    // 去掉长字段仍装不下时整份放弃。
    let response = runtime
        .handle(write(&mounted, 2, "title", &body), &viewer)
        .await
        .unwrap();
    let html = morph_html(&response);
    assert!(!html.contains(STORE_SCRIPT), "{html}");
    assert!(html.contains("data-livecell-store-truncated=\"1\""));
}
