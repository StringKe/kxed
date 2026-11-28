//! 表单写入失败的反馈位置：非字段的服务错误常驻在提交区上方，不发通知，下一次提交清除；
//! 新建与编辑页声明离开守卫，只读页不声明。

use super::derived::{field_errors, morphed, runtime_for};
use super::pages::runtime_for as notes_runtime;
use super::support::{Drafts, Notes};
use crate::resource::{ResourceError, ACTION_SAVE};
use kxed_livecell_sdui::{Effect, ServerMessage, Viewer};
use serde_json::json;

const ALERT: &str = "class=\"kxed-alert";
const TOAST: &str = "data-notification-id=";
const CONFIRM_LEAVE: &str = "data-livecell-confirm-leave=";
const UNSAVED: &str = "data-kxed-unsaved";

fn page_html(reply: &ServerMessage) -> String {
    reply
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } if html.contains("kxed-resource-form") => Some(html.clone()),
            _ => None,
        })
        .expect("form morph")
}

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
    let html = page_html(conflict);
    let alert = html.find(ALERT).expect("service error alert");
    assert!(html[alert..].contains("role=\"alert\""), "{html}");
    assert!(html[alert..].contains("Title is taken"), "{html}");
    assert!(
        alert < html.find("kxed-resource-form-actions").unwrap(),
        "{html}"
    );
    assert!(html.contains(UNSAVED), "{html}");
    assert!(!morphed(conflict, TOAST));
    assert!(field_errors(conflict).is_empty());
    assert!(drafts.data().created.is_empty());

    let rejected = page
        .set("field:title", "")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    assert_eq!(field_errors(rejected), ["title"]);
    assert!(!morphed(rejected, ALERT));
    assert!(!morphed(rejected, TOAST));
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
    let html = page_html(failed);
    assert!(
        html.contains(ALERT) && html.contains("Storage is unavailable"),
        "{html}"
    );
    assert!(html.contains(UNSAVED), "{html}");
    assert!(!morphed(failed, TOAST));

    let saved = page
        .set("field:title", "Renamed")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    assert_eq!(drafts.data().updated, [json!({"title": "Renamed"})]);
    let html = page_html(saved);
    assert!(!html.contains(ALERT), "{html}");
    assert!(
        html.contains(CONFIRM_LEAVE) && !html.contains(UNSAVED),
        "{html}"
    );
    assert!(
        morphed(saved, TOAST),
        "a saved edit keeps its brief status feedback"
    );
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
