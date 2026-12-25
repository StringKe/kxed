//! 面包屑的所属列表段带回 `return_to` 记着的列表查询；地址上没有或不是本列表时仍是裸列表地址。

use super::Access;
use crate::fly::panel::Panel;
use crate::fly::resource::tests::support::Notes;
use crate::sdui::{LivecellRuntime, Viewer};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

async fn edit_page(query: Option<&str>) -> String {
    let runtime = LivecellRuntime::default();
    let notes = Notes::seed();
    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .resource(notes)
        .register(&runtime)
        .unwrap();
    runtime
        .mount("/admin/notes/1/edit", query, Viewer::authenticated("alice"))
        .await
        .unwrap()
        .html
}

fn breadcrumb(html: &str) -> &str {
    let start = html.find("kxed-breadcrumbs").expect("breadcrumb");
    let end = start + html[start..].find("</nav>").expect("breadcrumb end");
    &html[start..end]
}

#[tokio::test]
async fn the_list_segment_of_the_breadcrumb_keeps_the_list_query() {
    let html = edit_page(Some(
        "return_to=%2Fadmin%2Fnotes%3Fnotes_sort%3Dtitle%26notes_dir%3Ddesc",
    ))
    .await;
    let trail = breadcrumb(&html);
    assert!(
        trail.contains("href=\"/admin/notes?notes_sort=title&amp;notes_dir=desc\""),
        "{trail}"
    );

    for query in [None, Some("return_to=%2Fadmin%2Fusers%3Fx%3D1")] {
        let html = edit_page(query).await;
        let trail = breadcrumb(&html);
        assert!(
            trail.contains("href=\"/admin/notes\""),
            "{query:?}: {trail}"
        );
        assert!(!trail.contains("Note details"), "{query:?}: {trail}");
    }
}

#[tokio::test]
async fn an_edit_opened_from_the_detail_links_the_detail_between_list_and_edit() {
    for key in ["title", "id"] {
        for direction in ["asc", "desc"] {
            let query = format!(
                "return_to=%2Fadmin%2Fnotes%3Fnotes_sort%3D{key}%26notes_dir%3D{direction}"
            );
            let html =
                crate::fly::strip_kx_anchors(&edit_page(Some(&format!("from=view&{query}"))).await);
            let trail = breadcrumb(&html);
            let list = trail
                .find(&format!(
                    "href=\"/admin/notes?notes_sort={key}&amp;notes_dir={direction}\""
                ))
                .expect("list segment");
            let detail = trail
                .find(&format!("href=\"/admin/notes/1?{query}\""))
                .expect("detail segment");
            assert!(list < detail, "{trail}");
            assert!(trail[detail..].contains(">First note</a>"), "{trail}");
            assert!(!trail.contains("Note details"), "{trail}");
        }
    }
}

#[tokio::test]
async fn the_detail_segment_falls_back_to_the_generic_name_when_the_record_is_missing() {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .resource(Notes::seed())
        .register(&runtime)
        .unwrap();
    let html = runtime
        .mount(
            "/admin/notes/99/edit",
            Some("from=view"),
            Viewer::authenticated("alice"),
        )
        .await
        .unwrap()
        .html;
    let html = crate::fly::strip_kx_anchors(&html);
    assert!(breadcrumb(&html).contains(">Note details</a>"), "{html}");
}
