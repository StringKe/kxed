//! 写入失败的反馈位置：表单的非字段错误常驻在提交区上方，不发通知，下一次提交清除；删除被拒写在确认弹窗里；
//! 新建与编辑页声明离开守卫，只读页不声明。

use super::derived::{field_errors, morphed, runtime_for};
use super::modals::open_all;
use super::pages::runtime_for as notes_runtime;
use super::support::{Drafts, Notes};
use crate::fly::resource::{ACTION_DELETE, ACTION_SAVE, ResourceError};
use crate::sdui::Viewer;
use serde_json::json;

const ALERT: &str = "class=\"kxed-alert";
const TOAST: &str = "data-notification-id=";
const CONFIRM_LEAVE: &str = "data-livecell-confirm-leave=";
const UNSAVED: &str = "data-kxed-unsaved";

#[tokio::test]
async fn a_create_conflict_stays_above_the_submit_area_until_the_next_submit() {
    let drafts = Drafts::seed();
    drafts.fail_next_write(ResourceError::conflict("Title is taken"));
    let runtime = runtime_for(&drafts);
    let mut page = runtime
        .test("/draft-notes/create", Viewer::anonymous())
        .await
        .unwrap();
    let first = page.html().to_owned();
    let first = first.as_str();
    assert!(
        first.contains(CONFIRM_LEAVE) && !first.contains(UNSAVED),
        "{first}"
    );
    // 提示文案由 page root 按 page locale 给出，表单只特化提交超限的说明。
    assert!(first.contains("data-livecell-limit-message="), "{first}");
    for copy in [
        "leave-title",
        "leave-message",
        "limit-title",
        "limit-dismiss",
    ] {
        let attribute = format!("data-livecell-{copy}=");
        assert!(!first.contains(&attribute), "{attribute}: {first}");
    }

    let conflict = page
        .set("field:title", "Plan")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    assert!(!morphed(conflict, TOAST));
    assert!(field_errors(conflict).is_empty());
    let html = page.html();
    let alert = html.find(ALERT).expect("service error alert");
    assert!(html[alert..].contains("role=\"alert\""), "{html}");
    assert!(html[alert..].contains("Title is taken"), "{html}");
    assert!(
        alert < html.find("kxed-resource-form-actions").unwrap(),
        "{html}"
    );
    assert!(html.contains(UNSAVED), "{html}");
    assert!(drafts.data().created.is_empty());

    let rejected = page
        .set("field:title", "")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    assert_eq!(field_errors(rejected), ["title"]);
    assert!(!morphed(rejected, TOAST));
    page.assert_dont_see(ALERT);
}

#[tokio::test]
async fn a_failed_edit_save_keeps_the_error_on_the_form_and_a_saved_form_drops_the_guard() {
    let drafts = Drafts::seed();
    drafts.fail_next_write(ResourceError::failed("Storage is unavailable"));
    let runtime = runtime_for(&drafts);
    let mut page = runtime
        .test("/draft-notes/1/edit", Viewer::anonymous())
        .await
        .unwrap();
    let failed = page
        .set("field:title", "Renamed")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    assert!(!morphed(failed, TOAST));
    page.assert_see(ALERT)
        .assert_see("Storage is unavailable")
        .assert_see(UNSAVED);

    let saved = page
        .set("field:title", "Renamed")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    assert_eq!(drafts.data().updated, [json!({"title": "Renamed"})]);
    assert!(
        morphed(saved, TOAST),
        "a saved edit keeps its brief status feedback"
    );
    page.assert_dont_see(ALERT)
        .assert_see(CONFIRM_LEAVE)
        .assert_dont_see(UNSAVED);
}

/// 业务拒绝写在仍开着的删除弹窗里；系统故障照旧由页面反馈，不登记校验错误，弹窗随之收起。
#[tokio::test]
async fn a_refused_delete_explains_itself_inside_the_open_dialog() {
    for (path, params) in [
        ("/notes", vec![json!("1")]),
        ("/notes/1", vec![]),
        ("/notes/1/edit", vec![]),
    ] {
        let notes = Notes::seed();
        let runtime = notes_runtime(&notes);
        let mut page = runtime.test(path, Viewer::anonymous()).await.unwrap();
        open_all(&mut page, "delete").await;

        notes.fail_next_delete(ResourceError::conflict("Two orders still use it"));
        let refused = page.call(ACTION_DELETE, params.clone()).await.unwrap();
        assert!(!morphed(refused, TOAST), "{path}");
        let errors = field_errors(refused);
        assert!(
            errors.len() == 1 && errors[0].starts_with("$modal:"),
            "{path}: {errors:?}"
        );
        let html = page.html();
        let error = html.find("kxed-modal-error").expect("dialog error");
        assert!(
            html[error..].contains("Two orders still use it"),
            "{path}: {html}"
        );
        assert!(!html.contains(ALERT), "{path}: {html}");

        notes.fail_next_delete(ResourceError::failed("Storage is unavailable"));
        let failed = page.call(ACTION_DELETE, params).await.unwrap();
        assert!(field_errors(failed).is_empty(), "{path}");
        // 列表页用通知反馈，详情页与编辑页写在页面里。
        let notified = morphed(failed, "Storage is unavailable");
        page.assert_dont_see("kxed-modal-error");
        assert!(
            notified || page.html().contains("Storage is unavailable"),
            "{path}"
        );
        assert_eq!(notes.titles(), ["First note", "Second note"], "{path}");
    }
}

#[tokio::test]
async fn create_and_edit_forms_ask_the_browser_to_validate_before_saving() {
    let drafts = Drafts::seed();
    let runtime = runtime_for(&drafts);
    for path in ["/draft-notes/create", "/draft-notes/1/edit"] {
        let page = runtime.test(path, Viewer::anonymous()).await.unwrap();
        let html = page.html();
        assert!(
            html.contains("data-livecell-validate-scope=")
                && html.contains("data-livecell-validate=\"true\""),
            "{path}: {html}"
        );
    }
}

#[tokio::test]
async fn read_only_pages_do_not_declare_the_leave_guard() {
    let notes = Notes::seed();
    let runtime = notes_runtime(&notes);
    for path in ["/notes", "/notes/1"] {
        let page = runtime.test(path, Viewer::anonymous()).await.unwrap();
        let html = page.html();
        assert!(!html.contains(CONFIRM_LEAVE), "{path}: {html}");
    }
}
