//! 换进程重挂的行为：重挂重建组件并回放浏览器捕获的表单态，`MountCtx::reason()` 用于拦截一次性副作用。

use super::support::Notes;
use crate::resource::{CreatePage, EditPage, ResourceAccess};
use kxed_livecell_sdui::{
    LiveErrorKind, LivecellRuntime, MountError, MountReason, RuntimeError, Viewer,
};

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

/// 新建页重挂：草稿只在 Initial 占一次号，重挂把离线期间输入的标题放回表单。
#[tokio::test]
async fn remount_replays_the_form_without_repeating_one_shot_effects() {
    let notes = Notes::seed();
    let runtime = recovering_runtime(&notes);
    let viewer = Viewer::anonymous();
    let mut page = runtime
        .test("/notes/create", viewer)
        .await
        .expect("mount create");
    assert_eq!(notes.mounts(), vec![MountReason::Initial]);
    assert_eq!(notes.drafts(), 1);

    let remounted = page
        .set("field:title", "kept while offline")
        .remount_on(&runtime, "/notes/create")
        .await
        .expect("remount create");

    assert_eq!(
        notes.mounts(),
        vec![MountReason::Initial, MountReason::Remount]
    );
    assert_eq!(notes.drafts(), 1, "Remount 重复执行了一次性副作用");
    assert_eq!(remounted.restored(), 1);
    remounted.assert_see("kept while offline");
    // 重挂本身不写库：记录集合停在原处。
    assert_eq!(notes.titles(), ["First note", "Second note"]);
}

/// 编辑页重挂：记录重新取回，页面不依赖重挂前实例的内存状态，占号仍然只发生一次。
#[tokio::test]
async fn edit_page_reloads_the_record_on_remount() {
    let notes = Notes::seed();
    let runtime = recovering_runtime(&notes);
    let viewer = Viewer::anonymous();
    let mut page = runtime
        .test("/notes/2/edit", viewer)
        .await
        .expect("mount edit");
    assert!(page.html().contains("Second note"));
    assert_eq!(notes.drafts(), 1);

    let remounted = page
        .remount_on(&runtime, "/notes/2/edit")
        .await
        .expect("remount edit");

    assert_eq!(
        notes.mounts(),
        vec![MountReason::Initial, MountReason::Remount]
    );
    assert_eq!(notes.drafts(), 1, "Remount 重复执行了一次性副作用");
    remounted.assert_see("Second note");
}

/// 恢复能力关闭时重挂被拒。关掉之后组件不该被重建，占号次数因此不动。
#[tokio::test]
async fn remount_is_refused_while_recovery_is_off() {
    let notes = Notes::seed();
    let runtime = recovering_runtime(&notes);
    let viewer = Viewer::anonymous();
    let mut page = runtime
        .test("/notes/create", viewer)
        .await
        .expect("mount create");
    runtime.set_recovery_enabled(false);

    let refused = page.remount_on(&runtime, "/notes/create").await;

    assert!(refused.is_err());
    assert_eq!(notes.mounts(), vec![MountReason::Initial]);
    assert_eq!(notes.drafts(), 1);
}

#[tokio::test]
async fn remount_rechecks_revoked_permissions_before_loading_the_record() {
    let notes = Notes::seed();
    let runtime = recovering_runtime(&notes);
    let viewer = Viewer::anonymous();
    let mut page = runtime.test("/notes/2/edit", viewer).await.unwrap();
    notes.set_access(ResourceAccess::none());
    let remounted = page.remount_on(&runtime, "/notes/2/edit").await.unwrap();
    remounted
        .assert_see("permission to view or change these records")
        .assert_dont_see("Second note");
    assert_eq!(notes.drafts(), 1);
    assert_eq!(notes.mounts(), [MountReason::Initial]);
}

/// 重挂遇权限查询暂时故障：整次重挂按依赖不可用失败，浏览器保留表单待故障消失后重试恢复输入。
#[tokio::test]
async fn remount_defers_transient_failures_and_keeps_the_offline_input() {
    let notes = Notes::seed();
    let runtime = recovering_runtime(&notes);
    let viewer = Viewer::anonymous();
    for path in ["/notes/create", "/notes/2/edit"] {
        let mut page = runtime.test(path, viewer.clone()).await.expect("mount");
        page.set("field:title", "kept while offline");
        notes.fail_access(1);
        let deferred = page.remount_on(&runtime, path).await.err();
        assert!(
            matches!(
                deferred,
                Some(RuntimeError::Navigation(MountError::Component(ref error)))
                    if error.kind() == LiveErrorKind::Unavailable
            ),
            "{path}: {deferred:?}"
        );
        let retried = page
            .remount_on(&runtime, path)
            .await
            .expect("retry after the dependency recovers");
        retried.assert_see("kept while offline");
    }
}

/// 站内导航遇暂时故障同样整次失败，当前页保持原样，不跳到一张错误页。
#[tokio::test]
async fn navigation_defers_transient_failures() {
    let notes = Notes::seed();
    let runtime = recovering_runtime(&notes);
    let viewer = Viewer::anonymous();
    let mut page = runtime
        .test("/notes/create", viewer)
        .await
        .expect("mount create");
    notes.fail_access(1);

    let deferred = page.navigate("/notes/2/edit").await.err();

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
