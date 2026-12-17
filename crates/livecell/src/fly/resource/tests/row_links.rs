//! `row_links` 的链接与动作、删除共用每行 3 个的平铺上限：链接排在最前平铺，超出的动作收进「More」。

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
    // 平铺的是「查看」、链接与「More」触发；收进菜单的动作触发不带 aria-haspopup，删除也在菜单里。
    let links = row.matches("href=\"/notes/1/history\"").count();
    let triggers = row
        .split("<button")
        .skip(1)
        .map(|rest| &rest[..rest.find('>').unwrap_or(rest.len())])
        .filter(|tag| tag.contains("aria-haspopup=") && !tag.contains("role=\"menuitem\""))
        .count();
    assert_eq!((links, links + triggers), (1, 2), "{row}");
    // 链接与「查看」同一种灰色 subtle 小按钮，不是蓝色文字链接。
    let href = row.find("href=\"/notes/1/history\"").expect("history link");
    let tag = &row[row[..href].rfind("<a").expect("link tag")..];
    let tag = &tag[..tag.find('>').expect("tag end")];
    assert!(tag.contains("kxed-color-gray"), "{tag}");
    assert_eq!(row.matches("role=\"menuitem\"").count(), 4, "{row}");
    let menu = &row[row.find("kxed-menu-panel").expect("row menu panel")..];
    assert!(!menu.contains("/notes/1/history"), "{row}");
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
    // 名称与操作列里的「查看」各指向详情页。
    for id in [1, 2] {
        assert_eq!(
            row(id).matches(&format!("href=\"/notes/{id}\"")).count(),
            2,
            "{}",
            row(id)
        );
    }
    assert!(row(1).contains("href=\"/notes/1/edit"), "{}", row(1));
    assert!(!row(2).contains("/notes/2/edit"), "{}", row(2));
}

#[tokio::test]
async fn delete_moves_into_more_once_a_row_has_view_and_edit() {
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
    // 第 1 行查看、编辑与「More」，删除只在菜单里；第 2 行只有「查看」，删除平铺在行尾。
    assert!(!row(1).contains("kxed-row-wide-only"), "{}", row(1));
    assert!(
        row(1).contains(">View<") && row(1).contains(">Edit<"),
        "{}",
        row(1)
    );
    let menu = &row(1)[row(1).find("kxed-menu-panel").expect("row menu")..];
    assert_eq!(
        super::modals::markers(menu, "delete").len(),
        1,
        "{}",
        row(1)
    );
    assert!(row(2).contains("kxed-row-wide-only"), "{}", row(2));
    assert!(!row(2).contains(">Edit<"), "{}", row(2));
}
