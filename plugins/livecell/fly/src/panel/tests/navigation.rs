use super::{Access, Counter, Flaky};
use crate::panel::Panel;
use crate::resource::tests::support::Notes;
use crate::{ResourceAccess, ResourceContract, ResourceError, ResourceFuture, ResourceRoutes};
use kxed_livecell_sdui::infolist::Infolist;
use kxed_livecell_sdui::table::{
    record_loader, MemoryRecords, RecordSource, Table, TableQuery, TableState,
};
use kxed_livecell_sdui::{LivecellRuntime, MountError, Schema, Viewer};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::Arc;

fn workbench_with_notes(notes: &Notes) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    let resource = notes.clone();
    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .page("work", "Workbench", || Counter {
            calls: Arc::default(),
            drops: Arc::default(),
        })
        .resource(move || resource.clone())
        .register(&runtime)
        .unwrap();
    runtime
}

#[tokio::test]
async fn a_denied_resource_hides_its_entry_without_failing_other_pages() {
    let notes = Notes::seed();
    notes.require_viewer(Viewer::authenticated("bob"));
    let runtime = workbench_with_notes(&notes);
    let page = runtime
        .mount("/admin/work", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    assert!(page.html.as_str().contains("Protected workbench"));
    assert!(page.html.as_str().contains("href=\"/admin/work\""));
    assert!(!page.html.as_str().contains("href=\"/admin/notes\""));
}

#[tokio::test]
async fn a_failed_resource_visibility_check_still_fails_the_mount() {
    let notes = Notes::seed();
    notes.fail_access(1);
    let runtime = workbench_with_notes(&notes);
    assert!(matches!(
        runtime
            .mount("/admin/work", None, Viewer::authenticated("alice"))
            .await,
        Err(MountError::Unavailable(_))
    ));
}

/// 授权存储短暂故障时首屏与重挂得到的是可重试的依赖不可用，而不是组件缺陷；恢复后同一路径正常挂载。
#[tokio::test]
async fn a_failed_panel_access_query_is_a_retryable_unavailable_mount() {
    let runtime = LivecellRuntime::default();
    let access = Arc::new(Flaky(AtomicUsize::new(1)));
    Panel::new("admin", "/admin", access)
        .page("work", "Workbench", || Counter {
            calls: Arc::default(),
            drops: Arc::default(),
        })
        .register(&runtime)
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    assert!(matches!(
        runtime.mount("/admin/work", None, viewer.clone()).await,
        Err(MountError::Unavailable(detail)) if detail.contains("Session store timed out")
    ));
    assert_eq!(runtime.stats().pages, 0);
    let page = runtime.mount("/admin/work", None, viewer).await.unwrap();
    assert!(page.html.as_str().contains("Protected workbench"));
}

#[tokio::test]
async fn record_pages_extend_the_breadcrumb_back_to_their_list() {
    let notes = Notes::seed();
    let runtime = workbench_with_notes(&notes);
    let alice = Viewer::authenticated("alice");
    let list = runtime
        .mount("/admin/notes", None, alice.clone())
        .await
        .unwrap();
    let list = list.html.as_str();
    assert!(!list.contains("class=\"kxed-breadcrumbs\""), "{list}");
    for (path, current) in [
        ("/admin/notes/1", "First note"),
        ("/admin/notes/1/edit", "Edit First note"),
        ("/admin/notes/create", "New Note"),
    ] {
        let page = runtime.mount(path, None, alice.clone()).await.unwrap();
        let html = page.html.as_str();
        let start = html.find("class=\"kxed-breadcrumbs\"").expect("breadcrumb");
        let trail = &html[start..start + html[start..].find("</ol>").expect("breadcrumb end")];
        let owner = trail.find("href=\"/admin/notes\"").expect("list link");
        let here = trail.find("aria-current=\"page\"").expect("current page");
        assert!(
            owner < here && trail[here..].contains(current),
            "{path}: {trail}"
        );
    }
}

/// 当前页被拒时导航条目按拒绝处理，Resource 的异步可见性不会再发查询；
/// 否则这次注入的查询失败会把 Forbidden 变成组件错误。
#[tokio::test]
async fn a_denied_current_page_skips_resource_visibility_checks() {
    let notes = Notes::seed();
    notes.fail_access(1);
    let runtime = workbench_with_notes(&notes);
    assert!(matches!(
        runtime
            .mount("/admin/work", None, Viewer::authenticated("bob"))
            .await,
        Err(MountError::Forbidden)
    ));
}

/// kxed 默认不做词形变化，`plural_label` 落回 `label`：列表导航段与详情页找不到记录时
/// 退回的资源名会是同一个词，用它重现并验证面包屑不会相邻重复。
struct Widgets;

impl ResourceContract for Widgets {
    type Record = Value;
    type Id = u64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/widgets")
    }

    fn label() -> String {
        "Widget".to_string()
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
    }

    fn form() -> Schema {
        Schema::new()
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone())
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn record_id(record: &Value) -> u64 {
        record.get("id").and_then(Value::as_u64).unwrap_or_default()
    }

    fn access<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _id: Option<&'a u64>,
    ) -> ResourceFuture<'a, ResourceAccess> {
        Box::pin(async { Ok(ResourceAccess::all()) })
    }

    fn records(&self, _viewer: &Viewer) -> Arc<dyn RecordSource> {
        record_loader(|query: TableQuery| async move {
            MemoryRecords::new(Vec::new()).load(&query).await
        })
    }

    fn find<'a>(&'a self, _viewer: &'a Viewer, _id: &'a u64) -> ResourceFuture<'a, Value> {
        Box::pin(async { Err(ResourceError::not_found("Widget not found")) })
    }

    fn create<'a>(&'a self, _viewer: &'a Viewer, _data: &'a Value) -> ResourceFuture<'a, u64> {
        Box::pin(async { Ok(1) })
    }

    fn update<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _id: &'a u64,
        _data: &'a Value,
    ) -> ResourceFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    fn delete<'a>(&'a self, _viewer: &'a Viewer, _id: &'a u64) -> ResourceFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test]
async fn a_missing_record_keeps_the_breadcrumb_free_of_a_duplicate_tail_segment() {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .resource(|| Widgets)
        .register(&runtime)
        .unwrap();
    let page = runtime
        .mount("/admin/widgets/99", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    let html = page.html.as_str();
    let start = html.find("class=\"kxed-breadcrumbs\"").expect("breadcrumb");
    let trail = &html[start..start + html[start..].find("</ol>").expect("breadcrumb end")];
    assert_eq!(trail.matches("Widget").count(), 1, "{trail}");
    assert!(
        html.contains("<h1 class=\"kxed-resource-page-heading\">Record not found</h1>"),
        "{html}"
    );
}
