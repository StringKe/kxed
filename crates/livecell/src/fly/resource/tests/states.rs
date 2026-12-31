//! 页面状态与操作呈现：读取失败、无权与不存在各自渲染成可区分的结构（两种空态在 `empty_states`），删除用 Popconfirm，行操作超过上限时收进菜单。断言全部落在真实 mount 出的 HTML 上。

use super::modals::{markers, open_all};
use super::pages::runtime_for;
use super::support::Notes;
use crate::fly::resource::ACTION_SAVE;
use crate::fly::{ResourceAccess, ResourceError, ResourceOperation};
use crate::sdui::{Effect, Viewer};

pub(super) async fn mount(notes: &Notes, path: &str, query: Option<&str>) -> String {
    runtime_for(notes)
        .mount(path, query, Viewer::anonymous())
        .await
        .expect("mount page")
        .html
}

#[tokio::test]
async fn a_retryable_read_failure_stays_inside_the_table() {
    let notes = Notes::seed();
    notes.fail_loads(1);
    let html = mount(&notes, "/notes", None).await;
    assert!(html.contains("data-state=\"error\""), "{html}");
    assert!(html.contains("role=\"alert\""), "{html}");
    assert!(html.contains("Database busy"), "{html}");
    assert!(!html.contains("data-status="), "{html}");
}

#[tokio::test]
async fn a_denied_list_renders_the_forbidden_result_instead_of_an_empty_table() {
    let notes = Notes::seed();
    notes.set_access(ResourceAccess::none());
    let html = mount(&notes, "/notes", None).await;
    assert!(html.contains("data-status=\"403\""), "{html}");
    assert!(html.contains("role=\"status\""), "{html}");
    assert!(html.contains("Access denied"), "{html}");
    assert!(
        html.contains("permission to view or change these records"),
        "{html}"
    );
    assert!(
        !html.contains("<table") && !html.contains("class=\"kxed-empty\""),
        "{html}"
    );
    assert!(!html.contains("First note"), "{html}");
}

#[tokio::test]
async fn a_denied_create_page_says_create_not_view_or_change() {
    let notes = Notes::seed();
    for access in [
        ResourceAccess::none(),
        ResourceAccess::none().allow(ResourceOperation::List),
        ResourceAccess::none().allow(ResourceOperation::View),
    ] {
        notes.set_access(access);
        let html = mount(&notes, "/notes/create", None).await;
        assert!(html.contains("data-status=\"403\""), "{html}");
        assert!(
            html.contains("permission to create these records"),
            "{html}"
        );
        assert!(!html.contains("view or change"), "{html}");
    }
}

#[tokio::test]
async fn a_failed_list_authorization_renders_an_error_result_with_retry() {
    let notes = Notes::seed();
    notes.fail_access(1);
    let html = mount(&notes, "/notes", None).await;
    assert!(html.contains("data-status=\"error\""), "{html}");
    assert!(html.contains("role=\"alert\""), "{html}");
    assert!(
        html.contains("Unable to load")
            && html.contains("The operation failed")
            && !html.contains("Permissions unavailable"),
        "{html}"
    );
    let extra = &html[html.find("kxed-result-extra").expect("result actions")..];
    assert!(
        extra.contains("href=\"/notes\"") && extra.contains("Try again"),
        "{html}"
    );
    assert!(
        extra.contains("<a class=\"kxed-button kxed-color-primary kxed-button-filled\""),
        "{html}"
    );
}

#[tokio::test]
async fn a_missing_record_renders_not_found_with_a_way_back() {
    let notes = Notes::seed();
    for path in ["/notes/99", "/notes/99/edit"] {
        let html = mount(&notes, path, None).await;
        assert!(
            html.contains("role=\"status\" data-status=\"404\""),
            "{path}: {html}"
        );
        assert!(!html.contains("data-status=\"error\""), "{path}: {html}");
        assert!(
            html.contains("Record not found") && html.contains("Note not found"),
            "{path}: {html}"
        );
        assert!(
            !html.contains("<h1 class=\"kxed-resource-page-heading\">Record not found</h1>"),
            "{path}: {html}"
        );
        let extra = &html[html.find("kxed-result-extra").expect("result actions")..];
        assert!(
            extra.contains("href=\"/notes\"") && extra.contains("Back to Notes"),
            "{path}: {html}"
        );
        // 这一页唯一的出路是主按钮，与 Panel 的 404 结果页一致。
        assert!(
            extra.contains("<a class=\"kxed-button kxed-color-primary kxed-button-filled\""),
            "{path}: {html}"
        );
        assert!(!extra.contains("Try again"), "{path}: {html}");
    }
}

#[tokio::test]
async fn a_denied_record_renders_forbidden_and_hides_the_record() {
    let notes = Notes::seed();
    notes.set_record_access(1, ResourceAccess::none());
    for path in ["/notes/1", "/notes/1/edit"] {
        let html = mount(&notes, path, None).await;
        assert!(html.contains("data-status=\"403\""), "{path}: {html}");
        assert!(html.contains("Back to Notes"), "{path}: {html}");
        assert!(!html.contains("First note"), "{path}: {html}");
        assert!(!html.contains("role=\"alertdialog\""), "{path}: {html}");
    }
}

#[tokio::test]
async fn a_failed_record_load_offers_retry_on_the_same_address() {
    let notes = Notes::seed();
    notes.fail_access(1);
    let html = mount(&notes, "/notes/1/edit", None).await;
    assert!(html.contains("data-status=\"error\""), "{html}");
    let extra = &html[html.find("kxed-result-extra").expect("result actions")..];
    assert!(
        extra.contains("href=\"/notes/1/edit\"") && extra.contains("Try again"),
        "{html}"
    );
    assert!(extra.contains("href=\"/notes\""), "{html}");
}

#[tokio::test]
async fn delete_uses_a_modal_on_rows_and_record_headers() {
    let notes = Notes::seed();
    for id in [1, 2] {
        notes.allow_action("rename", Some(id), true);
        notes.allow_action("archive", Some(id), true);
    }
    let runtime = runtime_for(&notes);
    let mut page = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    // 每行有「编辑」与动作时删除只收在「More」里，宽窄屏共用这一份；关着时只有外壳。
    assert_eq!(markers(page.html(), "delete").len(), 2, "{}", page.html());
    assert!(!page.html().contains("kxed-modal-panel"), "{}", page.html());
    let list = open_all(&mut page, "delete").await;
    assert_eq!(list.matches("kxed-modal-panel").count(), 2, "{list}");
    assert!(!list.contains("kxed-popconfirm-panel"), "{list}");
    assert!(!list.contains("role=\"alertdialog\""), "{list}");
    assert!(!list.contains("kxed-row-wide-only"), "{list}");
    assert!(!list.contains("kxed-row-narrow-only"), "{list}");
    assert!(list.contains("Delete this note?"), "{list}");

    let mut page = runtime
        .test("/notes/1/edit", Viewer::anonymous())
        .await
        .unwrap();
    assert_eq!(markers(page.html(), "delete").len(), 1, "{}", page.html());
    let edit = open_all(&mut page, "delete").await;
    assert_eq!(edit.matches("kxed-modal-panel").count(), 1, "{edit}");
    assert!(!edit.contains("kxed-popconfirm-panel"), "{edit}");
    assert!(!edit.contains("role=\"alertdialog\""), "{edit}");
}

/// 没写变体的行内资源动作取行内位置默认（小号 subtle，颜色不变），删除触发显式写了灰色 subtle；页头删除显式描边。
#[tokio::test]
async fn row_operations_default_to_small_subtle_and_header_delete_folds_as_danger() {
    let notes = Notes::seed();
    notes.allow_action("rename", Some(1), true);
    // 第 1 行动作与删除都平铺；第 2 行只有删除，也平铺在行尾。
    let readonly_rows = Notes::seed();
    for id in [1, 2] {
        readonly_rows.set_record_access(id, view_and_delete());
    }
    readonly_rows.allow_action("rename", Some(1), true);
    let html = mount(&readonly_rows, "/notes", None).await;
    let tags: Vec<&str> = html
        .split("<button")
        .skip(1)
        .map(|rest| &rest[..rest.find('>').unwrap()])
        .filter(|tag| {
            !tag.contains("role=\"menuitem\"") && tag.contains("x-ref=\"kxedActionTrigger\"")
        })
        .collect();
    assert_eq!(tags.len(), 3, "{tags:#?}");
    for tag in &tags {
        assert!(tag.contains("kxed-button-subtle"), "{tag}");
        assert!(!tag.contains("kxed-button-outline"), "{tag}");
    }
    let rename = tags
        .iter()
        .find(|tag| tag.contains("kxed-color-primary"))
        .expect("row rename trigger");
    assert!(rename.contains("kxed-color-primary"), "{rename}");
    assert!(rename.contains("data-kxed-size=\"compact-xs\""), "{rename}");
    let delete = tags
        .iter()
        .find(|tag| tag.contains("kxed-color-danger"))
        .expect("row delete trigger");
    assert!(delete.contains("kxed-color-danger"), "{delete}");
    assert!(delete.contains("data-kxed-size=\"compact-xs\""), "{delete}");

    // 编辑页头只有删除一项时也收在「More」里，仍是危险色并要弹窗确认。
    let edit = header(&mount(&Notes::seed(), "/notes/1/edit", None).await);
    let (inline, folded) = split_more(&edit);
    assert!(markers(inline, "delete").is_empty(), "{edit}");
    assert!(!markers(folded, "delete").is_empty(), "{edit}");
    assert!(folded.contains("kxed-color-danger"), "{edit}");
}

#[tokio::test]
async fn rows_beyond_the_inline_limit_fold_the_rest_into_a_menu() {
    let notes = Notes::seed();
    // 不能编辑的行没有「编辑」，平铺名额只由动作与删除占用。
    for id in [1, 2] {
        notes.set_record_access(id, view_and_delete());
    }
    for name in ["rename", "archive", "duplicate"] {
        notes.allow_action(name, Some(1), true);
    }
    for name in ["rename", "archive"] {
        notes.allow_action(name, Some(2), true);
    }
    let html = crate::fly::strip_kx_anchors(&mount(&notes, "/notes", None).await);
    // 超过两个操作时只平铺前两个动作：第 1 行把 duplicate 与删除收进「More」，第 2 行菜单只会剩删除，于是删除平铺，窄屏另有一个只装删除的菜单。
    assert_eq!(html.matches("aria-haspopup=\"menu\"").count(), 2, "{html}");
    assert_eq!(html.matches("role=\"menuitem\"").count(), 3, "{html}");
    assert_eq!(
        html.matches("data-livecell-key=\"menu:row-narrow-").count(),
        1
    );
    let haspopup = html
        .find("aria-haspopup=\"menu\"")
        .expect("row menu trigger");
    let menu = &html[haspopup..];
    // 行内触发键只有图标，名称在 aria-label 上。
    let start = html[..haspopup].rfind("<button").expect("trigger start");
    let trigger = &html[start..haspopup + menu.find("</button>").expect("trigger end")];
    assert!(trigger.contains("aria-label=\"More\""), "{html}");
    assert!(trigger.contains("kxed-color-primary"), "{trigger}");
    assert!(!trigger.contains(">More<"), "{html}");
    assert_eq!(markers(&html, "delete").len(), 3, "{html}");
    assert!(!html.contains("role=\"alertdialog\""), "{html}");
    // 行内与页头的「More」是同一个 Menu 组件，不经 ActionGroup 外壳。
    assert!(html.contains("data-livecell-key=\"menu:row-1\""), "{html}");
    assert!(
        !html.contains("data-livecell-key=\"action-group:"),
        "{html}"
    );
    // 菜单项与页头「More」同为 md 档，面板不带尺寸。
    let panel = &menu[menu.find("kxed-menu-panel").expect("row menu panel")..];
    let panel = &panel[..panel.find('>').expect("panel tag")];
    assert!(!panel.contains("data-kxed-size"), "{panel}");
}

#[tokio::test]
async fn header_operations_beyond_the_limit_fold_into_a_more_menu_with_delete_last() {
    let notes = Notes::seed();
    for name in ["rename", "archive", "duplicate"] {
        notes.allow_action(name, Some(1), true);
    }
    let edit = header(&mount(&notes, "/notes/1/edit", None).await);
    let (inline, folded) = split_more(&edit);
    assert!(
        inline.contains("rename") && inline.contains("archive"),
        "{edit}"
    );
    assert!(inline.contains(">More<"), "{edit}");
    assert!(
        !folded.contains("rename") && !folded.contains("archive"),
        "{edit}"
    );
    assert!(folded.contains("duplicate"), "{edit}");
    assert_eq!(folded.matches("role=\"menuitem\"").count(), 2, "{edit}");
    assert_eq!(folded.matches("role=\"separator\"").count(), 1, "{edit}");
    let delete = folded
        .find(&markers(folded, "delete")[0])
        .expect("delete modal shell");
    assert!(
        delete > folded.find("role=\"separator\"").unwrap(),
        "{edit}"
    );

    let view = header(&mount(&notes, "/notes/1", None).await);
    let (inline, folded) = split_more(&view);
    assert!(
        inline.contains("href=\"/notes/1/edit?from=view\"") && inline.contains("rename"),
        "{view}"
    );
    assert!(
        folded.contains("archive") && folded.contains("duplicate"),
        "{view}"
    );
    assert_eq!(folded.matches("role=\"menuitem\"").count(), 3, "{view}");
    let delete = folded
        .find(&markers(folded, "delete")[0])
        .expect("delete follows access on the detail page");
    assert!(
        delete > folded.find("role=\"separator\"").unwrap(),
        "{view}"
    );
}

/// 编辑、一个动作与「More」刚好占满三个名额：菜单里只有删除时也不平铺。
#[tokio::test]
async fn header_delete_stays_in_the_more_menu_even_when_alone() {
    let notes = Notes::seed();
    notes.allow_action("rename", Some(1), true);
    let view = header(&mount(&notes, "/notes/1", None).await);
    let (inline, folded) = split_more(&view);
    assert!(inline.contains("rename"), "{view}");
    assert!(markers(inline, "delete").is_empty(), "{view}");
    assert!(!markers(folded, "delete").is_empty(), "{view}");
    assert_eq!(folded.matches("role=\"menuitem\"").count(), 1, "{view}");
    assert!(!folded.contains("role=\"separator\""), "{view}");
    // 详情页的「编辑」是描边按钮，不是实心主色。
    let href = view
        .find("href=\"/notes/1/edit?from=view\"")
        .expect("edit link");
    let tag_start = view[..href].rfind('<').expect("edit tag");
    let tag = &view[tag_start..tag_start + view[tag_start..].find('>').unwrap()];
    assert!(tag.contains("kxed-button-default"), "{tag}");
    assert!(!tag.contains("kxed-button-filled"), "{tag}");
}

/// 页头按记录裁决可见性后不再用页面上下文重算：读记录字段的 `visible` 放行的 `in_more_menu` 动作留在「More」里。
#[tokio::test]
async fn header_more_menu_keeps_actions_made_visible_by_the_record() {
    for (id, allowed) in [(1, true), (1, false), (2, true), (2, false)] {
        let notes = Notes::seed();
        notes.allow_action("retire", Some(id), allowed);
        let view = header(&mount(&notes, &format!("/notes/{id}"), None).await);
        let visible = id == 1 && allowed;
        assert_eq!(!markers(&view, "retire").is_empty(), visible, "{view}");
        if visible {
            let (_, folded) = split_more(&view);
            assert!(!markers(folded, "retire").is_empty(), "{view}");
        }
    }
}

#[tokio::test]
async fn an_unconfirmed_create_leaves_the_form_for_the_list() {
    let notes = Notes::seed();
    notes.fail_next_create(ResourceError::unconfirmed("Check the list"));
    let runtime = runtime_for(&notes);
    let mut page = runtime
        .test("/notes/create", Viewer::anonymous())
        .await
        .expect("mount create");
    let saved = page
        .set("field:title", "Third note")
        .submit(ACTION_SAVE)
        .await
        .expect("save event");
    assert!(
        saved
            .effects
            .iter()
            .any(|effect| matches!(effect, Effect::Navigate { url } if url == "/notes")),
        "{:?}",
        saved.effects
    );
    assert_eq!(notes.titles(), ["First note", "Second note", "Third note"]);
}

fn header(html: &str) -> String {
    let start = html
        .find("kxed-resource-page-actions")
        .expect("header actions");
    let end = html.find("kxed-resource-page-body").expect("page body");
    html[start..end].to_string()
}

fn split_more(header: &str) -> (&str, &str) {
    assert!(
        header.contains("data-livecell-key=\"menu:resource-page-header\""),
        "{header}"
    );
    let panel = header
        .find("id=\"kxed-menu-resource-page-header\"")
        .expect("more menu panel");
    header.split_at(panel)
}

/// 能查看、能删除但不能编辑的行。
fn view_and_delete() -> ResourceAccess {
    ResourceAccess::none()
        .allow(ResourceOperation::View)
        .allow(ResourceOperation::Delete)
}
