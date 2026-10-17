//! 换进程重挂的行为。重挂重建组件并回放浏览器捕获的表单态，
//! 但它不是业务的一次开始：`MountCtx::reason()` 让契约能挡住一次性副作用。

use super::support::Notes;
use crate::resource::{CreatePage, EditPage, ResourceAccess};
use kxed_livecell_sdui::{
    ClientKind, ClientMessage, ComponentUpdate, Effect, LiveErrorKind, LivecellRuntime, MountError,
    MountReason, MountedPage, RuntimeError, ServerMessage, Viewer, PROTOCOL_VERSION,
};
use serde_json::json;

/// 只注册两条写入页面的 runtime，并打开恢复能力：关掉时 `remount` 直接拒绝。
fn recovering_runtime(notes: &Notes) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_enabled(true);
    let create = notes.clone();
    runtime
        .page("/notes/create", move || CreatePage::make(create.clone()))
        .expect("create route");
    let edit = notes.clone();
    runtime
        .page("/notes/{id}/edit", move || EditPage::make(edit.clone()))
        .expect("edit route");
    runtime
}

fn remount_message(
    dead: &MountedPage,
    target: &str,
    updates: Vec<ComponentUpdate>,
) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: dead.connection.clone(),
        page: dead.page.clone(),
        guard: None,
        csrf: dead.csrf.clone(),
        revision: dead.revision,
        event_id: "remount-1".to_string(),
        kind: ClientKind::Remount,
        target: target.to_string(),
        payload: json!({}),
        updates,
        calls: Vec::new(),
    }
}

fn field_update(path: &str, value: serde_json::Value) -> ComponentUpdate {
    ComponentUpdate {
        path: path.to_string(),
        value,
    }
}

fn morph_html(response: &ServerMessage) -> &str {
    response
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .expect("morph effect")
}

/// 新建页重挂：草稿只在 Initial 占一次号，重挂把离线期间输入的标题放回表单。
#[tokio::test]
async fn remount_replays_the_form_without_repeating_one_shot_effects() {
    let notes = Notes::seed();
    let runtime = recovering_runtime(&notes);
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/notes/create", None, viewer.clone())
        .await
        .expect("mount create");
    assert_eq!(notes.mounts(), vec![MountReason::Initial]);
    assert_eq!(notes.drafts(), 1);

    let remounted = runtime
        .remount(
            remount_message(
                &mounted,
                "/notes/create",
                vec![field_update("field:title", json!("kept while offline"))],
            ),
            &viewer,
            Some(&mounted.session),
        )
        .await
        .expect("remount create");

    assert_eq!(
        notes.mounts(),
        vec![MountReason::Initial, MountReason::Remount]
    );
    assert_eq!(notes.drafts(), 1, "Remount 重复执行了一次性副作用");
    assert_eq!(remounted.restored, 1);
    let html = morph_html(&remounted.response);
    assert!(html.contains("kept while offline"), "{html}");
    // 重挂本身不写库：记录集合停在原处。
    assert_eq!(notes.titles(), ["First note", "Second note"]);
}

/// 编辑页重挂：记录重新取回，页面因此不依赖旧进程的任何残留，占号仍然只发生一次。
#[tokio::test]
async fn edit_page_reloads_the_record_on_remount() {
    let notes = Notes::seed();
    let runtime = recovering_runtime(&notes);
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/notes/2/edit", None, viewer.clone())
        .await
        .expect("mount edit");
    assert!(mounted.html.__rendered().contains("Second note"));
    assert_eq!(notes.drafts(), 1);

    let remounted = runtime
        .remount(
            remount_message(&mounted, "/notes/2/edit", Vec::new()),
            &viewer,
            Some(&mounted.session),
        )
        .await
        .expect("remount edit");

    assert_eq!(
        notes.mounts(),
        vec![MountReason::Initial, MountReason::Remount]
    );
    assert_eq!(notes.drafts(), 1, "Remount 重复执行了一次性副作用");
    assert!(morph_html(&remounted.response).contains("Second note"));
}

/// 恢复能力关闭时重挂被拒。关掉之后组件不该被重建，占号次数因此不动。
#[tokio::test]
async fn remount_is_refused_while_recovery_is_off() {
    let notes = Notes::seed();
    let runtime = recovering_runtime(&notes);
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/notes/create", None, viewer.clone())
        .await
        .expect("mount create");
    runtime.set_recovery_enabled(false);

    let refused = runtime
        .remount(
            remount_message(&mounted, "/notes/create", Vec::new()),
            &viewer,
            Some(&mounted.session),
        )
        .await;

    assert!(refused.is_err());
    assert_eq!(notes.mounts(), vec![MountReason::Initial]);
    assert_eq!(notes.drafts(), 1);
}

#[tokio::test]
async fn remount_rechecks_revoked_permissions_before_loading_the_record() {
    let notes = Notes::seed();
    let runtime = recovering_runtime(&notes);
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/notes/2/edit", None, viewer.clone())
        .await
        .unwrap();
    notes.set_access(ResourceAccess::none());
    let remounted = runtime
        .remount(
            remount_message(&mounted, "/notes/2/edit", Vec::new()),
            &viewer,
            Some(&mounted.session),
        )
        .await
        .unwrap();
    let html = morph_html(&remounted.response);
    assert!(html.contains("permission to view or change these records"));
    assert!(!html.contains("Second note"));
    assert_eq!(notes.drafts(), 1);
    assert_eq!(notes.mounts(), [MountReason::Initial]);
}

/// 重挂遇权限查询暂时故障：整次重挂按依赖不可用失败，浏览器据此保留表单再试，
/// 不换成错误页吃掉离线期间的输入；故障消失后同一请求恢复输入。
#[tokio::test]
async fn remount_defers_transient_failures_and_keeps_the_offline_input() {
    let notes = Notes::seed();
    let runtime = recovering_runtime(&notes);
    let viewer = Viewer::anonymous();
    for path in ["/notes/create", "/notes/2/edit"] {
        let mounted = runtime
            .mount(path, None, viewer.clone())
            .await
            .expect("mount");
        let message = || {
            let input = field_update("field:title", json!("kept while offline"));
            remount_message(&mounted, path, vec![input])
        };
        notes.fail_access(1);
        let deferred = runtime
            .remount(message(), &viewer, Some(&mounted.session))
            .await
            .err();
        assert!(
            matches!(
                deferred,
                Some(RuntimeError::Navigation(MountError::Component(ref error)))
                    if error.kind() == LiveErrorKind::Unavailable
            ),
            "{path}: {deferred:?}"
        );
        let retried = runtime
            .remount(message(), &viewer, Some(&mounted.session))
            .await
            .expect("retry after the dependency recovers");
        let html = morph_html(&retried.response);
        assert!(html.contains("kept while offline"), "{path}: {html}");
    }
}

/// 站内导航遇暂时故障同样整次失败，当前页保持原样，不跳到一张错误页。
#[tokio::test]
async fn navigation_defers_transient_failures() {
    let notes = Notes::seed();
    let runtime = recovering_runtime(&notes);
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/notes/create", None, viewer.clone())
        .await
        .expect("mount create");
    let mut navigate = remount_message(&mounted, "/notes/2/edit", Vec::new());
    navigate.kind = ClientKind::Navigate;
    navigate.event_id = "navigate-1".to_string();
    notes.fail_access(1);

    let deferred = runtime.handle(navigate, &viewer).await.err();

    assert!(
        matches!(
            deferred,
            Some(RuntimeError::Navigation(MountError::Component(ref error)))
                if error.kind() == LiveErrorKind::Unavailable
        ),
        "{deferred:?}"
    );
    assert_eq!(notes.mounts(), [MountReason::Initial]);
}
