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

/// 敏感字段页：password 默认敏感，显式 restorable() 的 password 回到默认行为。
struct SecretsPage;

impl LiveComponent for SecretsPage {
    fn mount<'a>(
        &'a mut self,
        _context: &'a mut crate::MountContext<'_>,
    ) -> crate::ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut crate::EventContext<'_>,
    ) -> crate::ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, context: crate::RenderContext<'_>) -> crate::Html {
        crate::Html::fragment([
            context.render(crate::TextInput::make("name").live()),
            context.render(crate::TextInput::make("password").password().live()),
            context.render(crate::TextInput::make("pin").password().restorable()),
        ])
    }
}

fn write(mounted: &MountedPage, revision: u64, path: &str, value: &str) -> crate::ClientMessage {
    crate::ClientMessage {
        version: crate::PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        csrf: mounted.csrf.clone(),
        revision,
        event_id: format!("e{revision}-{path}"),
        kind: ClientKind::Event,
        target: format!("field:{path}"),
        payload: json!({"value": value}),
        updates: vec![field_update(&format!("field:{path}"), json!(value))],
        calls: Vec::new(),
    }
}

#[tokio::test]
async fn sensitive_fields_stay_out_of_the_store_snapshot_and_carry_no_restore_marker() {
    let runtime = LivewireRuntime::default();
    runtime.recovery(true);
    runtime.page("/secrets", || SecretsPage).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/secrets", None, viewer.clone())
        .await
        .unwrap();
    assert!(mounted
        .html
        .as_str()
        .contains("data-livewire-restore=\"field:name\""));
    assert!(!mounted
        .html
        .as_str()
        .contains("data-livewire-restore=\"field:password\""));
    // restorable() 撤销敏感标记，password 类型本身不再决定恢复行为。
    assert!(mounted
        .html
        .as_str()
        .contains("data-livewire-restore=\"field:pin\""));

    runtime
        .handle(write(&mounted, 0, "name", "alice"), &viewer)
        .await
        .unwrap();
    runtime
        .handle(write(&mounted, 1, "pin", "0000"), &viewer)
        .await
        .unwrap();
    let response = runtime
        .handle(write(&mounted, 2, "password", "hunter2"), &viewer)
        .await
        .unwrap();
    // 控件自身仍回显当前值（morph 不能把用户正在输入的框清空），
    // 被剥掉的是会被持久化并在重挂时回传的那两条：store 快照与 restore 标记。
    let html = morph_html(&response);
    let snapshot = html.split_once(STORE_SCRIPT).expect("store snapshot").1;
    let snapshot = snapshot
        .split_once("</script>")
        .expect("store snapshot end")
        .0;
    assert_eq!(snapshot, "{\"name\":\"alice\",\"pin\":\"0000\"}");
    assert!(
        !html.contains("data-livewire-restore=\"field:password\""),
        "{html}"
    );
}

#[tokio::test]
async fn host_limits_replace_the_construction_time_store_budget() {
    let runtime = LivewireRuntime::default();
    runtime.recovery(true);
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
    runtime.host_limits(64, 256);
    let bounded = runtime
        .handle(write(&mounted, 1, "name", &bulk), &viewer)
        .await
        .unwrap();
    assert!(morph_html(&bounded).contains("data-livewire-store-truncated=\"1\""));
}
