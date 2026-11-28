//! `Panel::relation` 挂进来的关联页带 Panel 外壳，面包屑在所属列表与当前页之间链回父记录详情；父参数写错时注册失败。

use super::Access;
use crate::fly::panel::Panel;
use crate::fly::resource::tests::support::Notes;
use crate::fly::{RelationPages, ResourceRoutes};
use crate::sdui::{LivecellRuntime, MountError, Viewer};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn comments(base: &str) -> RelationPages<u64, Notes> {
    RelationPages::new(ResourceRoutes::new(base), "note", |_: u64| Notes::seed())
}

fn panel() -> Panel {
    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true)))).resource(Notes::seed())
}

async fn page(runtime: &LivecellRuntime, path: &str) -> String {
    runtime
        .mount(path, None, Viewer::authenticated("alice"))
        .await
        .unwrap()
        .html
        .__rendered()
        .to_string()
}

fn breadcrumb(html: &str) -> &str {
    let start = html.find("kxed-breadcrumbs").expect("breadcrumb");
    let end = start + html[start..].find("</nav>").expect("breadcrumb end");
    &html[start..end]
}

#[tokio::test]
async fn relation_pages_inside_a_panel_have_the_shell_and_a_way_back_to_the_owner() {
    let runtime = LivecellRuntime::default();
    panel()
        .relation::<Notes>(comments("/notes/{note}/comments"))
        .register(&runtime)
        .unwrap();
    for path in ["/admin/notes/1/comments", "/admin/notes/1/comments/2/edit"] {
        let html = page(&runtime, path).await;
        assert!(html.contains("kxed-panel-sidebar"), "{path}: {html}");
        assert!(html.contains("kxed-panel-topbar"), "{path}: {html}");
        let trail = breadcrumb(&html);
        let list = trail
            .find("href=\"/admin/notes\"")
            .expect("owner list segment");
        let owner = trail
            .find("href=\"/admin/notes/1\"")
            .expect("owner detail segment");
        assert!(list < owner, "{path}: {trail}");
        assert!(
            trail[owner..].contains(">Note details</a>"),
            "{path}: {trail}"
        );
    }
}

#[tokio::test]
async fn a_relation_whose_owner_is_not_in_its_base_fails_panel_registration() {
    let runtime = LivecellRuntime::default();
    let registered = panel()
        .relation::<Notes>(comments("/notes/{id}/comments"))
        .register(&runtime);
    assert!(matches!(registered, Err(MountError::InvalidPath)));
}
