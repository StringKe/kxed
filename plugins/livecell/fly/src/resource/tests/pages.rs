//! 四个页面骨架的行为，全部经真实 runtime 走一遍 mount 与 wire 事件，
//! 断言落在渲染出的 HTML 与数据集合的最终状态上。

use super::support::Notes;
use crate::resource::{
    CreatePage, EditPage, ListPage, ResourceAccess, ResourceOperation, ViewPage, ACTION_DELETE,
    ACTION_SAVE,
};
use kxed_livecell_sdui::{
    ClientKind, ClientMessage, ComponentCall, ComponentUpdate, Effect, LivecellRuntime,
    MountedPage, Viewer, PROTOCOL_VERSION,
};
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

pub(crate) fn message(
    page: &MountedPage,
    event_id: &str,
    revision: u64,
    updates: Vec<ComponentUpdate>,
    calls: Vec<ComponentCall>,
) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: page.connection.clone(),
        page: page.page.clone(),
        guard: None,
        csrf: page.csrf.clone(),
        revision,
        event_id: event_id.to_string(),
        kind: ClientKind::Event,
        target: "$batch".to_string(),
        payload: json!({}),
        updates,
        calls,
    }
}

pub(crate) fn call(method: &str, params: Vec<serde_json::Value>) -> ComponentCall {
    ComponentCall {
        method: method.to_string(),
        params,
        metadata: json!({}),
    }
}

pub(crate) fn update(path: &str, value: serde_json::Value) -> ComponentUpdate {
    ComponentUpdate {
        path: path.to_string(),
        value,
    }
}

#[tokio::test]
async fn list_page_renders_records_and_resource_links() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let mounted = runtime
        .mount("/notes", None, Viewer::anonymous())
        .await
        .expect("mount list");
    let html = mounted.html.__rendered();
    assert!(html.contains("kxed-resource-page-heading"));
    assert!(html.contains("Notes"));
    assert!(html.contains("First note") && html.contains("Second note"));
    assert!(html.contains("/notes/create"));
    assert!(html.contains("/notes/1/edit"));
}

#[tokio::test]
async fn list_page_delete_action_removes_the_record() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let mounted = runtime
        .mount("/notes", None, Viewer::anonymous())
        .await
        .expect("mount list");
    let response = runtime
        .handle(
            message(
                &mounted,
                "delete-1",
                mounted.revision,
                Vec::new(),
                vec![call(ACTION_DELETE, vec![json!("1")])],
            ),
            &Viewer::anonymous(),
        )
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
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/notes", None, viewer.clone())
        .await
        .expect("mount list");
    notes.fail_loads(1);
    let first = runtime
        .handle(
            message(
                &mounted,
                "delete-1",
                mounted.revision,
                Vec::new(),
                vec![call(ACTION_DELETE, vec![json!("1")])],
            ),
            &viewer,
        )
        .await
        .expect("delete with a failed reload");
    assert_eq!(notes.titles(), vec!["Second note".to_string()]);
    let second = runtime
        .handle(
            message(
                &mounted,
                "delete-2",
                first.revision,
                Vec::new(),
                vec![call(ACTION_DELETE, vec![json!("2")])],
            ),
            &viewer,
        )
        .await
        .expect("delete after the source recovered");
    assert_eq!(second.error, None);
    assert!(notes.titles().is_empty(), "{:?}", notes.titles());
}

#[tokio::test]
async fn create_page_reports_validation_before_writing() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let mounted = runtime
        .mount("/notes/create", None, Viewer::anonymous())
        .await
        .expect("mount create");
    let rejected = runtime
        .handle(
            message(
                &mounted,
                "save-1",
                mounted.revision,
                Vec::new(),
                vec![call(ACTION_SAVE, Vec::new())],
            ),
            &Viewer::anonymous(),
        )
        .await
        .expect("rejected save");
    assert!(rejected
        .effects
        .iter()
        .any(|effect| matches!(effect, Effect::Validation { .. })));
    assert_eq!(notes.titles().len(), 2);

    let accepted = runtime
        .handle(
            message(
                &mounted,
                "save-2",
                rejected.revision,
                vec![update("field:title", json!("  Third note  "))],
                vec![call(ACTION_SAVE, Vec::new())],
            ),
            &Viewer::anonymous(),
        )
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
    let mounted = runtime
        .mount("/notes/2/edit", None, Viewer::anonymous())
        .await
        .expect("mount edit");
    assert!(mounted.html.__rendered().contains("Second note"));
    let saved = runtime
        .handle(
            message(
                &mounted,
                "edit-1",
                mounted.revision,
                vec![update("field:title", json!("Second note edited"))],
                vec![call(ACTION_SAVE, Vec::new())],
            ),
            &Viewer::anonymous(),
        )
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
    let list = runtime.mount("/notes", None, viewer.clone()).await.unwrap();
    let html = list.html.__rendered();
    assert!(
        html.contains("href=\"/notes/1\"") && html.contains("href=\"/notes/2\""),
        "{html}"
    );
    assert!(
        !html.contains("/notes/1/edit") && !html.contains("/notes/2/edit"),
        "{html}"
    );
    for id in [1, 2] {
        let view = runtime
            .mount(&format!("/notes/{id}"), None, viewer.clone())
            .await
            .unwrap();
        let shown = view.html.__rendered().contains("Delete this note?");
        assert_eq!(shown, id == 2, "{}", view.html.__rendered());
        let delete = vec![call(ACTION_DELETE, vec![])];
        let reply = runtime
            .handle(
                message(&view, "delete", view.revision, vec![], delete),
                &viewer,
            )
            .await
            .unwrap();
        assert_eq!(reply.error, None);
    }
    assert_eq!(notes.titles(), ["First note"]);
}

#[tokio::test]
async fn view_page_renders_the_infolist_and_edit_link() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let mounted = runtime
        .mount("/notes/1", None, Viewer::anonymous())
        .await
        .expect("mount view");
    let html = mounted.html.__rendered();
    assert!(html.contains("kxed-infolist"));
    assert!(html.contains("First note"));
    assert!(html.contains("/notes/1/edit"));
}

/// 四页各自的文档标题与页头标题。标题固定在页面类型上，页头在拿到记录之后换成
/// 记录名，因此两者不必相同。
#[tokio::test]
async fn every_resource_page_declares_its_own_title_and_heading() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let viewer = Viewer::anonymous();

    for (path, title, heading) in [
        ("/notes", "Notes", "Notes"),
        ("/notes/create", "New Note", "New Note"),
        ("/notes/2/edit", "Edit Note", "Edit Second note"),
        ("/notes/1", "Note", "First note"),
    ] {
        let mounted = runtime
            .mount(path, None, viewer.clone())
            .await
            .expect("mount resource page");
        let html = mounted.html.__rendered();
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

/// 页面 chrome 与文档标题共用一条来路：`MountedPage::chrome` 是宿主写 `<title>` 的入口，
/// 它必须与页面自己渲染出的 `data-kxed-title` 与 `<h1>` 一致，否则一张页面有两个标题。
#[tokio::test]
async fn the_page_chrome_carries_the_same_title_and_heading_as_the_rendered_page() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let viewer = Viewer::anonymous();

    for (path, title, heading) in [
        ("/notes", "Notes", "Notes"),
        ("/notes/create", "New Note", "New Note"),
        ("/notes/2/edit", "Edit Note", "Edit Second note"),
        ("/notes/1", "Note", "First note"),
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
