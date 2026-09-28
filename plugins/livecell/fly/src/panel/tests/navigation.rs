use super::{Access, Counter};
use crate::panel::Panel;
use crate::resource::tests::support::Notes;
use kxed_livecell_sdui::{LivecellRuntime, MountError, Viewer};
use std::sync::atomic::AtomicBool;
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
        Err(MountError::Component(_))
    ));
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
