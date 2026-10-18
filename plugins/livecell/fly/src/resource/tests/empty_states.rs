//! 列表的两种空：首次使用给新建入口，筛选为空保留表格并给清除筛选；
//! 没有新建权限时首次使用的说明不提新增。

use super::states::mount;
use super::support::Notes;
use crate::{ResourceAccess, ResourceOperation};

#[tokio::test]
async fn an_empty_list_without_filters_renders_the_first_use_empty_state() {
    let html = mount(&Notes::with_rows(0), "/notes", None).await;
    assert!(html.contains("class=\"kxed-empty\""), "{html}");
    assert!(html.contains("No Notes yet"), "{html}");
    assert!(
        html.contains("Notes appear here once they are added."),
        "{html}"
    );
    let actions = &html[html.find("kxed-empty-actions").expect("empty actions")..];
    assert!(actions.contains("href=\"/notes/create\""), "{html}");
    assert!(
        actions.contains("<a class=\"kxed-button kxed-color-primary\""),
        "{html}"
    );
    assert!(!html.contains("<table"), "{html}");
    assert!(!html.contains("data-status="), "{html}");
}

#[tokio::test]
async fn without_create_access_the_empty_state_does_not_promise_adding() {
    let notes = Notes::with_rows(0);
    notes.set_access(
        ResourceAccess::none()
            .allow(ResourceOperation::List)
            .allow(ResourceOperation::View),
    );
    let html = mount(&notes, "/notes", None).await;
    assert!(html.contains("No Notes yet"), "{html}");
    assert!(
        html.contains("Notes appear here when there are any."),
        "{html}"
    );
    assert!(!html.contains("once they are added"), "{html}");
    assert!(!html.contains("/notes/create"), "{html}");
}

#[tokio::test]
async fn a_filtered_empty_list_keeps_the_table_and_offers_clearing_filters() {
    let html = mount(&Notes::seed(), "/notes", Some("notes_s_title=zzz")).await;
    assert!(html.contains("<table"), "{html}");
    assert!(html.contains("data-state=\"empty\""), "{html}");
    assert!(html.contains("No matching Notes"), "{html}");
    assert!(html.contains("Clear filters"), "{html}");
    assert!(!html.contains("class=\"kxed-empty\""), "{html}");
    assert!(!html.contains("No Notes yet"), "{html}");
}
