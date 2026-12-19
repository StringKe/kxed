use super::ActionPositions;
use crate::admin;
use kxed::plugins::livecell::{LivecellRuntime, Viewer};

/// 取 label 之前最近的 `<button` 开标签，断言只看这一个控件；SSR 会在文字前插注释节点，不能按最近的 `<` 截。
fn tag_of(html: &str, label: &str) -> String {
    let end = html.find(&format!(">{label}")).expect(label);
    let start = html[..end].rfind("<button").expect("button tag");
    html[start..end].to_owned()
}

/// 只有图标的控件没有可见文字，按可访问名找它的开标签。
fn icon_tag_of(html: &str, label: &str) -> String {
    let at = html.find(&format!("aria-label=\"{label}\"")).expect(label);
    let start = html[..at].rfind("<button").expect("button tag");
    let end = at + html[at..].find('>').expect("tag closes");
    html[start..end].to_owned()
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn list_rows_and_detail_header_pick_position_defaults_and_explicit_wins() {
    let runtime = LivecellRuntime::default();
    admin::register(
        &runtime,
        crate::notes::Notes::seed(),
        ActionPositions::seed(),
        crate::shipments::Shipments::seed(),
    )
    .unwrap();

    let list = runtime
        .test("/action-positions", Viewer::anonymous())
        .await
        .unwrap();
    let html = list.html();
    let suspend = tag_of(html, "Suspend");
    assert!(suspend.contains("kxed-button-subtle"), "{suspend}");
    assert!(suspend.contains("kxed-color-danger"), "{suspend}");
    assert!(
        suspend.contains("data-kxed-size=\"compact-xs\""),
        "{suspend}"
    );
    let approve = tag_of(html, "Approve");
    assert!(approve.contains("kxed-button-light"), "{approve}");
    let remind = icon_tag_of(html, "Remind");
    assert!(remind.contains("class=\"kxed-action-icon "), "{remind}");
    assert!(remind.contains("kxed-button-subtle"), "{remind}");
    assert!(remind.contains("data-kxed-size=\"sm\""), "{remind}");
    let delete = html
        .split("<button")
        .find(|tag| tag.contains("kxed-row-wide-only"))
        .expect("第 4 行的删除平铺在行内");
    assert!(delete.contains("kxed-color-danger"), "{delete}");
    assert!(delete.contains("kxed-button-subtle"), "{delete}");

    let detail = runtime
        .test("/action-positions/1", Viewer::anonymous())
        .await
        .unwrap();
    let remind = icon_tag_of(detail.html(), "Remind");
    assert!(remind.contains("class=\"kxed-action-icon "), "{remind}");
    assert!(remind.contains("kxed-color-primary"), "{remind}");
    assert!(remind.contains("kxed-button-filled"), "{remind}");
    assert!(remind.contains("data-kxed-size=\"input-sm\""), "{remind}");

    let detail = runtime
        .test("/action-positions/2", Viewer::anonymous())
        .await
        .unwrap();
    let html = detail.html();
    let suspend = tag_of(html, "Suspend");
    assert!(suspend.contains("kxed-button-outline"), "{suspend}");
    assert!(suspend.contains("kxed-color-danger"), "{suspend}");
    let approve = tag_of(html, "Approve");
    assert!(approve.contains("kxed-button-light"), "{approve}");
    assert!(!html.contains(">Remind"), "第 2 行不放行 Remind");
}
