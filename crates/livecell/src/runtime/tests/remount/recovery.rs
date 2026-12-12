use super::super::*;
use super::support::*;
use crate::{ClientKind, RemountReason};
use serde_json::json;
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn remount_rebuilds_the_page_with_restored_form_state() {
    let runtime = form_runtime(Arc::new(Mutex::new(Vec::new())));
    let viewer = Viewer::anonymous();
    let dead = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    let event = crate::ClientMessage {
        version: crate::PROTOCOL_VERSION,
        connection: dead.connection.clone(),
        page: dead.page.clone(),
        guard: None,
        csrf: dead.csrf.clone(),
        revision: 0,
        event_id: "e1".to_string(),
        kind: ClientKind::Event,
        target: "field:name".to_string(),
        payload: json!({"value": "alice"}),
        updates: vec![field_update("field:name", json!("alice"))],
        calls: Vec::new(),
        last_applied_seq: None,
    };
    runtime.handle(event, &viewer).await.unwrap();

    // 旧 page 仍注册在 session 里：重挂产物必须继承同一个 session。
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
    assert!(!remounted.session_changed);
    assert_eq!(remounted.session, dead.session);
    assert_eq!(remounted.restored, 2);
    let response = &remounted.response;
    assert_ne!(response.page, dead.page);
    assert_eq!(response.revision, 0);
    assert_eq!(response.event_id.as_deref(), Some("r1"));
    assert!(response.connection.is_some() && response.csrf.is_some());
    assert!(matches!(
        &response.effects[..],
        [Effect::Morph { target, .. }] if target == &dead.page
    ));
    let html = morph_html(response);
    assert!(html.contains(STORE_SCRIPT));
    assert!(html.contains("\"name\":\"restored\""));
    assert!(html.contains("\"note\":\"typed\""));
    // 旧 page 让位：registry 里只剩重挂产物。
    let pages = runtime.inner.pages.read().unwrap();
    assert!(!pages.contains_key(&dead.page));
    assert!(pages.contains_key(&response.page));
}

#[tokio::test]
async fn remount_forks_a_fresh_session_when_the_cookie_is_dead() {
    let runtime = form_runtime(Arc::new(Mutex::new(Vec::new())));
    let viewer = Viewer::anonymous();
    let remounted = runtime
        .remount(
            remount_message("dead-page-token", 0, "r1", "/form", Vec::new()),
            &viewer,
            Some("not-a-real-session"),
        )
        .await
        .unwrap();
    assert!(remounted.session_changed);
    assert_ne!(remounted.session, "not-a-real-session");
    assert_eq!(remounted.restored, 0);
}

#[tokio::test]
async fn remount_rejects_updates_outside_the_field_namespace() {
    let runtime = form_runtime(Arc::new(Mutex::new(Vec::new())));
    let viewer = Viewer::anonymous();
    let error = runtime
        .remount(
            remount_message(
                "dead-page-token",
                0,
                "r1",
                "/form",
                vec![field_update("component.value", json!("x"))],
            ),
            &viewer,
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(error, RuntimeError::InvalidMessage);
    // 防御失败后不留下半注册的 page。
    assert!(runtime.inner.pages.read().unwrap().is_empty());
    assert!(runtime.inner.sessions.read().unwrap().is_empty());
}

#[tokio::test]
async fn connect_on_dead_page_sends_an_echoing_remount_frame_when_recovery_is_on() {
    let runtime = form_runtime(Arc::new(Mutex::new(Vec::new())));
    let viewer = Viewer::anonymous();
    let dead = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    runtime.drop_page(&dead.page).await.unwrap();
    let message = remount_message(&dead.page, 7, "c1", "/form", Vec::new());
    let message = crate::ClientMessage {
        kind: ClientKind::Connect,
        target: "connect".to_string(),
        connection: dead.connection.clone(),
        csrf: dead.csrf.clone(),
        ..message
    };
    match runtime.connect(message, &viewer).await.unwrap() {
        ConnectOutcome::Remount(signal) => {
            assert_eq!(signal.page, dead.page);
            assert_eq!(signal.revision, 7);
            assert_eq!(
                serde_json::to_value(&signal.effects).unwrap(),
                json!([{ "kind": "remount", "reason": "gone" }])
            );
        }
        ConnectOutcome::Attached(_) => panic!("dead page must not attach"),
    }
}

#[tokio::test]
async fn forged_remount_effects_never_reach_the_browser() {
    let runtime = form_runtime(Arc::new(Mutex::new(Vec::new())));
    assert_eq!(
        runtime
            .broadcast(
                "public:x",
                Effect::Remount {
                    reason: RemountReason::Gone
                }
            )
            .await,
        Err(RuntimeError::InvalidResponse("remount effect"))
    );
    assert_eq!(
        runtime.broadcast_all(Effect::Remount {
            reason: RemountReason::Unavailable
        }),
        Err(RuntimeError::InvalidResponse("remount effect"))
    );
    // Effect::Custom 字段是 pub，outbound 的保留字校验是最后一道防线。
    let forged = ServerMessage {
        version: crate::PROTOCOL_VERSION,
        page: "p".to_string(),
        connection: None,
        csrf: None,
        event_id: None,
        revision: 0,
        returns: Vec::new(),
        dispatches: Vec::new(),
        error: None,
        assets: Vec::new(),
        effects: vec![Effect::Custom {
            kind: "remount".to_string(),
            payload: json!({}),
        }],
    };
    assert_eq!(
        runtime.encode_response(&forged),
        Err(RuntimeError::InvalidResponse("custom effect kind"))
    );
}

#[tokio::test]
async fn a_replayed_remount_returns_the_first_product_instead_of_minting_a_second_page() {
    let runtime = form_runtime(Arc::new(Mutex::new(Vec::new())));
    let viewer = Viewer::anonymous();
    let dead = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    let replayed = || remount_message(&dead.page, 0, "r1", "/form", Vec::new());
    let first = runtime
        .remount(replayed(), &viewer, Some(&dead.session))
        .await
        .unwrap();
    let second = runtime
        .remount(replayed(), &viewer, Some(&dead.session))
        .await
        .unwrap();
    assert_eq!(second.response.page, first.response.page);
    assert_eq!(second.response.connection, first.response.connection);
    assert_eq!(second.session, first.session);
    assert_eq!(second.session_changed, first.session_changed);
    // 重放不得再建一页：新建的 page 无人 drop，会一直占住 max_pages_per_session。
    assert_eq!(runtime.inner.pages.read().unwrap().len(), 1);
}

#[tokio::test]
async fn a_replay_hit_from_another_viewer_or_another_message_is_refused() {
    let runtime = form_runtime(Arc::new(Mutex::new(Vec::new())));
    let owner = Viewer::authenticated("owner");
    let dead = runtime.mount("/form", None, owner.clone()).await.unwrap();
    let first = runtime
        .remount(
            remount_message(&dead.page, 0, "r1", "/form", Vec::new()),
            &owner,
            Some(&dead.session),
        )
        .await
        .unwrap();
    assert_eq!(
        runtime
            .remount(
                remount_message(&dead.page, 0, "r1", "/form", Vec::new()),
                &Viewer::authenticated("intruder"),
                Some(&dead.session),
            )
            .await
            .unwrap_err(),
        RuntimeError::Unauthorized
    );
    assert_eq!(
        runtime
            .remount(
                remount_message(&dead.page, 0, "r1", "/form?other=1", Vec::new()),
                &owner,
                Some(&dead.session),
            )
            .await
            .unwrap_err(),
        RuntimeError::EventIdConflict
    );
    // 同 viewer 同消息的重放仍逐字段回放首次产物，浏览器超时重发不因此多建一页。
    let replayed = runtime
        .remount(
            remount_message(&dead.page, 0, "r1", "/form", Vec::new()),
            &owner,
            Some(&dead.session),
        )
        .await
        .unwrap();
    assert_eq!(replayed.response.page, first.response.page);
    assert_eq!(runtime.inner.pages.read().unwrap().len(), 1);
}

#[tokio::test]
async fn remount_with_a_foreign_page_token_neither_drops_it_nor_skips_the_capacity_gate() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_pages: 1,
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
    let owner = Viewer::authenticated("owner");
    let victim = runtime.mount("/form", None, owner.clone()).await.unwrap();
    let error = runtime
        .remount(
            remount_message(&victim.page, 0, "r1", "/form", Vec::new()),
            &Viewer::authenticated("intruder"),
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(error, RuntimeError::Navigation(MountError::Capacity));
    // 受害者的 page 既没被摘除也没让位；容量闸没有被别人的 token 短路。
    let pages = runtime.inner.pages.read().unwrap();
    assert_eq!(pages.len(), 1);
    assert!(pages.contains_key(&victim.page));
}

#[tokio::test]
async fn an_anonymous_remount_without_the_session_cookie_cannot_replace_another_anonymous_page() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_pages: 1,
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
    let victim = runtime
        .mount("/form", None, Viewer::anonymous())
        .await
        .unwrap();
    let error = runtime
        .remount(
            remount_message(&victim.page, 0, "r1", "/form", Vec::new()),
            &Viewer::anonymous(),
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(error, RuntimeError::Navigation(MountError::Capacity));
    let pages = runtime.inner.pages.read().unwrap();
    assert_eq!(pages.len(), 1);
    assert!(pages.contains_key(&victim.page));
}
