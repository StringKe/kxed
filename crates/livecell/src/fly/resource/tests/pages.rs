//! 四个页面骨架的行为，全部经真实 runtime 走一遍 mount 与 wire 事件，断言落在渲染出的 HTML 与数据集合的最终状态上。

use super::support::Notes;
use crate::fly::resource::{
    CreatePage, EditPage, ListPage, ResourceAccess, ResourceOperation, ViewPage, ACTION_DELETE,
    ACTION_SAVE,
};
use crate::sdui::{LivecellRuntime, Viewer};
use serde_json::json;

pub(super) fn runtime_for(notes: &Notes) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    let list = notes.clone();
    runtime
        .page("/notes", move || ListPage::make(list.clone()))
        .expect("list route");
    let create = notes.clone();
    runtime
        .page("/notes/create", move || CreatePage::make(create.clone()))
        .expect("create route");
    let view = notes.clone();
    runtime
        .page("/notes/{id}", move || ViewPage::make(view.clone()))
        .expect("view route");
    let edit = notes.clone();
    runtime
        .page("/notes/{id}/edit", move || EditPage::make(edit.clone()))
        .expect("edit route");
    runtime
}

#[tokio::test]
async fn list_page_renders_records_and_resource_links() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let page = runtime
        .test("/notes", Viewer::anonymous())
        .await
        .expect("mount list");
    page.assert_see("kxed-resource-page-heading")
        .assert_see("Notes")
        .assert_see("First note")
        .assert_see("Second note")
        .assert_see("/notes/create")
        .assert_see("/notes/1/edit");
}

#[tokio::test]
async fn list_page_delete_action_removes_the_record() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let mut page = runtime
        .test("/notes", Viewer::anonymous())
        .await
        .expect("mount list");
    let response = page
        .call(ACTION_DELETE, [json!("1")])
        .await
        .expect("delete event");
    assert_eq!(response.error, None);
    assert_eq!(notes.titles(), vec!["Second note".to_string()]);
}

/// 一次可重试的读取失败只是暂时状态：页面保留表格与动作，数据源恢复后下一个事件照常执行。
#[tokio::test]
async fn a_retryable_list_failure_leaves_the_page_usable() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let mut page = runtime
        .test("/notes", Viewer::anonymous())
        .await
        .expect("mount list");
    notes.fail_loads(1);
    page.call(ACTION_DELETE, [json!("1")])
        .await
        .expect("delete with a failed reload");
    assert_eq!(notes.titles(), vec!["Second note".to_string()]);
    let second = page
        .call(ACTION_DELETE, [json!("2")])
        .await
        .expect("delete after the source recovered");
    assert_eq!(second.error, None);
    assert!(notes.titles().is_empty(), "{:?}", notes.titles());
}

#[tokio::test]
async fn create_page_reports_validation_before_writing() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let mut page = runtime
        .test("/notes/create", Viewer::anonymous())
        .await
        .expect("mount create");
    page.submit(ACTION_SAVE).await.expect("rejected save");
    page.assert_has_errors();
    assert_eq!(notes.titles().len(), 2);

    let accepted = page
        .set("field:title", "  Third note  ")
        .submit(ACTION_SAVE)
        .await
        .expect("accepted save");
    assert_eq!(accepted.error, None);
    // 提交面跑过 Dehydrate 管线，写进集合的是 trim 之后的值。
    assert_eq!(notes.titles(), ["First note", "Second note", "Third note"]);
}

#[tokio::test]
async fn edit_page_loads_the_record_and_saves_changes() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let mut page = runtime
        .test("/notes/2/edit", Viewer::anonymous())
        .await
        .expect("mount edit");
    page.assert_see("Second note");
    let saved = page
        .set("field:title", "Second note edited")
        .submit(ACTION_SAVE)
        .await
        .expect("save event");
    assert_eq!(saved.error, None);
    assert_eq!(notes.titles(), ["First note", "Second note edited"]);
}

/// 只放行查看的行，整行链接退到详情页；详情页的删除跟随这条记录的 `Delete` 权限。
#[tokio::test]
async fn a_read_only_record_opens_its_detail_where_delete_follows_access() {
    let notes = Notes::seed();
    let read_only = ResourceAccess::none().allow(ResourceOperation::View);
    notes.set_record_access(1, read_only);
    notes.set_record_access(2, read_only.allow(ResourceOperation::Delete));
    let runtime = runtime_for(&notes);
    let viewer = Viewer::anonymous();
    let list = runtime.test("/notes", viewer.clone()).await.unwrap();
    let html = list.html();
    assert!(
        html.contains("href=\"/notes/1\"") && html.contains("href=\"/notes/2\""),
        "{html}"
    );
    assert!(
        !html.contains("/notes/1/edit") && !html.contains("/notes/2/edit"),
        "{html}"
    );
    for id in [1, 2] {
        let mut view = runtime
            .test(&format!("/notes/{id}"), viewer.clone())
            .await
            .unwrap();
        let shown = !super::modals::markers(view.html(), "delete").is_empty();
        assert_eq!(shown, id == 2, "{}", view.html());
        let reply = view.call(ACTION_DELETE, []).await.unwrap();
        assert_eq!(reply.error, None);
    }
    assert_eq!(notes.titles(), ["First note"]);
}

#[tokio::test]
async fn view_page_renders_the_infolist_and_edit_link() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let page = runtime
        .test("/notes/1", Viewer::anonymous())
        .await
        .expect("mount view");
    page.assert_see("kxed-infolist")
        .assert_see("First note")
        .assert_see("/notes/1/edit");
}

/// 四页各自的文档标题与页头标题。列表、新建、编辑的标题固定在页面类型上；
/// 详情页拿到记录后标题与页头都是记录名，标签页能分清是哪一条。
#[tokio::test]
async fn every_resource_page_declares_its_own_title_and_heading() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let viewer = Viewer::anonymous();

    for (path, title, heading) in [
        ("/notes", "Notes", "Notes"),
        ("/notes/create", "New Note", "New Note"),
        ("/notes/2/edit", "Edit Note", "Edit Second note"),
        ("/notes/1", "First note", "First note"),
    ] {
        let page = runtime
            .test(path, viewer.clone())
            .await
            .expect("mount resource page");
        let html = crate::fly::strip_kx_anchors(page.html());
        assert!(
            html.contains(&format!("data-kxed-title=\"{title}\"")),
            "{path} 没有写出 {title}: {html}"
        );
        assert!(
            html.contains(&format!(
                "<h1 class=\"kxed-resource-page-heading\">{heading}</h1>"
            )),
            "{path} 没有写出 {heading}: {html}"
        );
    }
}

/// 页面 chrome 与文档标题共用一条来路：`MountedPage::chrome` 是宿主写 `<title>` 的入口，它必须与页面自己渲染出的 `data-kxed-title` 与 `<h1>` 一致，否则一张页面有两个标题。
#[tokio::test]
async fn the_page_chrome_carries_the_same_title_and_heading_as_the_rendered_page() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let viewer = Viewer::anonymous();

    for (path, title, heading) in [
        ("/notes", "Notes", "Notes"),
        ("/notes/create", "New Note", "New Note"),
        ("/notes/2/edit", "Edit Note", "Edit Second note"),
        ("/notes/1", "First note", "First note"),
    ] {
        let mounted = runtime
            .mount(path, None, viewer.clone())
            .await
            .expect("mount resource page");
        assert_eq!(mounted.chrome.title_or(path), title, "{path} 的文档标题");
        assert_eq!(
            mounted.chrome.heading_or("fallback"),
            heading,
            "{path} 的页头标题"
        );
    }
}
