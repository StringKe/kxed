//! `row_links` 的链接与动作、删除共用 `row_inline_limit` 个平铺名额：链接排在动作前面，超出的收进「More」。

use super::states::mount;
use super::support::Notes;
use crate::fly::{ResourceAccess, ResourceOperation};

#[tokio::test]
async fn row_links_count_toward_the_row_operation_limit() {
    let notes = Notes::seed();
    notes.with_history(1);
    // 不能编辑的行没有「编辑」，名额只由「查看」、链接、动作与删除占用。
    notes.set_record_access(
        1,
        ResourceAccess::none()
            .allow(ResourceOperation::View)
            .allow(ResourceOperation::Delete),
    );
    for name in ["rename", "archive", "duplicate"] {
        notes.allow_action(name, Some(1), true);
    }
    let html = mount(&notes, "/notes", None).await;
    let start = html.find("data-livecell-key=\"row:1\"").expect("row 1");
    let row = &html[start..];
    let row = &row[..row.find("</tr>").expect("row end")];
    // 平铺前两个：链接与 rename；archive、duplicate 与删除依次收进「More」。
    assert_eq!(row.matches("href=\"/notes/1/history\"").count(), 1, "{row}");
    // 链接是灰色 subtle 小按钮，不是蓝色文字链接。
    let href = row.find("href=\"/notes/1/history\"").expect("history link");
    let tag = &row[row[..href].rfind("<a").expect("link tag")..];
    let tag = &tag[..tag.find('>').expect("tag end")];
    assert!(tag.contains("kxed-color-gray"), "{tag}");
    assert_eq!(row.matches("role=\"menuitem\"").count(), 3, "{row}");
    let menu = &row[row.find("kxed-menu-panel").expect("row menu panel")..];
    assert!(!menu.contains("/notes/1/history"), "{row}");
    assert!(!menu.contains("action.rename\""), "{row}");
    let at = |needle: &str| {
        menu.find(needle)
            .unwrap_or_else(|| panic!("{needle}: {row}"))
    };
    assert!(at("action.archive") < at("action.duplicate"), "{row}");
    assert!(!html.contains("/notes/2/history"), "{html}");
}

#[tokio::test]
async fn names_open_the_detail_page_and_updatable_rows_carry_an_edit_link() {
    let notes = Notes::seed();
    notes.set_record_access(
        2,
        ResourceAccess::none()
            .allow(ResourceOperation::View)
            .allow(ResourceOperation::Delete),
    );
    let html = mount(&notes, "/notes", None).await;
    let row = |id: u64| {
        let start = html
            .find(&format!("data-livecell-key=\"row:{id}\""))
            .expect("row");
        let rest = &html[start..];
        &rest[..rest.find("</tr>").expect("row end")]
    };
    // 只有名称指向详情页，行尾不重复放「查看」。
    for id in [1, 2] {
        assert_eq!(
            row(id).matches(&format!("href=\"/notes/{id}\"")).count(),
            1,
            "{}",
            row(id)
        );
        assert!(!row(id).contains(">View<"), "{}", row(id));
    }
    assert!(row(1).contains("href=\"/notes/1/edit"), "{}", row(1));
    assert!(!row(2).contains("/notes/2/edit"), "{}", row(2));
}

#[tokio::test]
async fn a_declared_record_url_covers_rows_without_an_automatic_address() {
    let notes = Notes::seed();
    notes.declare_record_url();
    notes.set_record_access(2, ResourceAccess::none().allow(ResourceOperation::List));
    let html = mount(&notes, "/notes", None).await;
    let link = |href: &str| {
        let at = html.find(&format!("href=\"{href}\"")).expect(href);
        let tag = &html[html[..at].rfind("<a").expect("link tag")..];
        &tag[..tag.find('>').expect("tag end")]
    };
    assert!(link("/owners/2").contains("data-kxed-row-link"), "{html}");
    assert!(link("/notes/1").contains("data-kxed-row-link"), "{html}");
    assert!(!html.contains("href=\"/owners/1\""), "{html}");
}

#[tokio::test]
async fn edit_and_delete_both_stay_inline() {
    let notes = Notes::seed();
    notes.set_record_access(
        2,
        ResourceAccess::none()
            .allow(ResourceOperation::View)
            .allow(ResourceOperation::Delete),
    );
    let html = mount(&notes, "/notes", None).await;
    let row = |id: u64| {
        let start = html
            .find(&format!("data-livecell-key=\"row:{id}\""))
            .expect("row");
        let rest = &html[start..];
        &rest[..rest.find("</tr>").expect("row end")]
    };
    // 第 1 行只有编辑与删除，两个都平铺；第 2 行不能编辑，删除平铺在行尾。
    assert!(row(1).contains("kxed-row-wide-only"), "{}", row(1));
    let edit = row(1).find(">Edit<").expect("edit link");
    let tag = &row(1)[row(1)[..edit].rfind("<a").expect("edit tag")..edit];
    assert!(tag.contains("kxed-color-primary"), "{tag}");
    assert!(!row(1).contains(">View<"), "{}", row(1));
    assert!(row(2).contains("kxed-row-wide-only"), "{}", row(2));
    assert!(!row(2).contains(">Edit<"), "{}", row(2));
}
