use super::{Access, Counter, Flaky};
use crate::fly::panel::Panel;
use crate::fly::resource::tests::support::Notes;
use crate::fly::{ResourceAccess, ResourceContract, ResourceError, ResourceRoutes};
use crate::sdui::table::{
    record_loader, MemoryRecords, RecordSource, SharedRecordSource, TableQuery,
};
use crate::sdui::{LiveErrorKind, LivecellRuntime, MountError, PreEscaped, Schema, Viewer};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::Arc;

fn workbench_with_notes(notes: &Notes) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    let title = "Workbench".to_string();
    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .page("work", &title, || Counter {
            calls: Arc::default(),
            drops: Arc::default(),
        })
        .resource(notes.clone())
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
    assert!(page.html.contains("Protected workbench"));
    assert!(page.html.contains("href=\"/admin/work\""));
    assert!(!page.html.contains("href=\"/admin/notes\""));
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
        Err(MountError::Component(error)) if error.kind() == LiveErrorKind::Unavailable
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
        Err(MountError::Component(error))
            if error.kind() == LiveErrorKind::Unavailable
                && error.detail().contains("Session store timed out")
    ));
    assert_eq!(runtime.metrics_snapshot().pages, 0);
    let page = runtime.mount("/admin/work", None, viewer).await.unwrap();
    assert!(page.html.contains("Protected workbench"));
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
        // 新建页末段只写动作，上一段已是资源列表名。
        ("/admin/notes/create", "New</span>"),
    ] {
        let page = runtime.mount(path, None, alice.clone()).await.unwrap();
        let html = crate::fly::strip_kx_anchors(&page.html);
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
        Err(MountError::Component(error)) if error.kind() == LiveErrorKind::Forbidden
    ));
}

/// kxed 默认不做词形变化，`plural_label` 落回 `label`：列表导航段与详情页找不到记录时退回的资源名会是同一个词，用它重现并验证面包屑不会相邻重复。
#[derive(Clone)]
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

    fn icon() -> Option<PreEscaped<String>> {
        Some(PreEscaped::new("W".to_owned()))
    }

    fn form() -> Schema {
        Schema::new()
    }

    async fn access(
        &self,
        _viewer: &Viewer,
        _id: Option<&u64>,
    ) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    fn records(&self, _viewer: &Viewer) -> SharedRecordSource {
        record_loader(|query: TableQuery| async move {
            MemoryRecords::new(Vec::new()).load(&query).await
        })
    }

    async fn find(&self, _viewer: &Viewer, _id: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found("Widget not found"))
    }

    async fn create(&self, _viewer: &Viewer, _data: &Value) -> Result<u64, ResourceError> {
        Ok(1)
    }

    async fn update(
        &self,
        _viewer: &Viewer,
        _id: &u64,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        Ok(())
    }

    async fn delete(&self, _viewer: &Viewer, _id: &u64) -> Result<(), ResourceError> {
        Ok(())
    }
}

#[tokio::test]
async fn a_missing_record_names_the_breadcrumb_tail_and_the_tab_title_record_not_found() {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .resource(Widgets)
        .register(&runtime)
        .unwrap();
    let page = runtime
        .mount("/admin/widgets/99", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    let html = crate::fly::strip_kx_anchors(&page.html);
    let start = html.find("class=\"kxed-breadcrumbs\"").expect("breadcrumb");
    let trail = &html[start..start + html[start..].find("</ol>").expect("breadcrumb end")];
    assert_eq!(trail.matches(">Widget<").count(), 1, "{trail}");
    assert_eq!(trail.matches(">Record not found<").count(), 1, "{trail}");
    assert!(!trail.contains("Widget details"), "{trail}");
    assert_eq!(
        page.chrome.title.as_deref(),
        Some("Record not found · admin")
    );
    assert!(
        !html.contains("kxed-resource-page-heading"),
        "结果页自带标题，页头不再重复：{html}"
    );
}

#[tokio::test]
async fn a_resource_icon_reaches_its_sidebar_entry() {
    let runtime = LivecellRuntime::default();
    let notes = Notes::seed();
    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .resource(Widgets)
        .resource(notes)
        .register(&runtime)
        .unwrap();
    let page = runtime
        .mount("/admin/widgets", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    let html = crate::fly::strip_kx_anchors(&page.html);
    assert!(
        html.contains("<span class=\"kxed-nav-item-icon\" aria-hidden=\"true\">W</span>"),
        "{html}"
    );
    assert!(
        html.contains("<span class=\"kxed-nav-initial\" aria-hidden=\"true\">N</span>"),
        "a resource without an icon falls back to its initial: {html}"
    );
}
