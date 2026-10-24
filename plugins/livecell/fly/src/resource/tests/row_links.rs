//! `row_links` 的链接与动作、删除共用每行 3 个的平铺上限：链接排在最前平铺，超出的动作收进「More」。

use super::states::mount;
use super::support::Notes;

#[tokio::test]
async fn row_links_count_toward_the_row_operation_limit() {
    let notes = Notes::seed();
    notes.with_history(1);
    for name in ["rename", "archive", "duplicate"] {
        notes.allow_action(name, Some(1), true);
    }
    let html = mount(&notes, "/notes", None).await;
    let start = html.find("data-livecell-key=\"row:1\"").expect("row 1");
    let row = &html[start..];
    let row = &row[..row.find("</tr>").expect("row end")];
    // 平铺的是链接、「More」触发与删除触发；收进菜单的动作触发不带 aria-haspopup。
    let links = row.matches("href=\"/notes/1/history\"").count();
    let controls = links + row.matches("aria-haspopup=").count();
    assert_eq!((links, controls), (1, 3), "{row}");
    assert_eq!(row.matches("role=\"menuitem\"").count(), 3, "{row}");
    let menu = &row[row.find("kxed-menu-panel").expect("row menu panel")..];
    assert!(!menu.contains("/notes/1/history"), "{row}");
    assert!(!html.contains("/notes/2/history"), "{html}");
}
