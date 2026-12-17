use super::*;
use crate::fly::strip_kx_anchors;
use crate::sdui::{
    ClosureCtx, Language, MemoryRecords, RenderCtx, RenderOperation, SchemaComponent,
    SchemaComponentExt, TableState, Viewer,
};
use serde_json::json;
use std::collections::BTreeMap;

#[tokio::test]
async fn users_table_shows_display_name_under_username_status_badge_and_renders_infolist() {
    let rows = vec![
        json!({"id": "2", "username": "bob", "display_name": "Bob Lee", "disabled": false, "totp_enabled": true, "you": false}),
        json!({"id": "3", "username": "carol", "display_name": "Carol", "disabled": true, "totp_enabled": false, "you": false}),
    ];
    let mut table_state = TableState::new("users", MemoryRecords::new(rows.clone()));
    table_state.load().await;

    let zh = Language::parse("zh-CN").unwrap();
    let page_lang = RenderCtx::new("p", 0).with_locale(zh.locale(), zh.catalog());
    let (no_errors, open) = (BTreeMap::new(), json!({}));
    let anonymous = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(
        &no_errors,
        &open,
        &anonymous,
        RenderOperation::Direct,
        false,
    )
    .with_page_language(page_lang);
    let table_view = table(&table_state);
    // 启停不再由状态列认领，留给行操作与详情页的动作。
    assert!(table_view.claimed_action_names().is_empty());
    let html = strip_kx_anchors(&table_view.render_schema_to_string(&ctx));

    assert!(html.contains("用户名 / 显示名"), "{html}");
    assert!(!html.contains(">显示名</th>"), "{html}");
    let bob = &html[html.find(">bob<").expect("username cell")..];
    assert!(bob.find("Bob Lee") < bob.find("kxed-badge"), "{html}");
    assert!(!html.contains("kxed-action-toggle"), "{html}");
    let carol = &html[html.find(">carol<").expect("username cell")..];
    let status = &carol[carol.find("kxed-badge").expect("status badge")..];
    assert!(status.contains("kxed-color-danger"), "{html}");
    assert!(status.contains("已停用"), "{html}");
    crate::fly::ops::tests::assert_csp_subset(&html);

    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let info_ctx =
        ClosureCtx::for_render(&errors, &rows[1], &viewer, RenderOperation::Direct, false)
            .with_language(zh.locale(), zh.catalog());
    let mut buf = crate::HtmlBuffer::new();
    let mut assets = crate::AssetCollector::new();
    let mut sink = crate::RenderSink::new(&mut buf, &mut assets);
    detail(&rows[1]).render_schema(&info_ctx, &mut sink);
    let info_html = strip_kx_anchors(&buf.into_string());
    assert!(info_html.contains("用户概览"), "{info_html}");
    assert!(info_html.contains("已停用"), "{info_html}");
    let status = &info_html[..info_html.find("已停用").expect("status value")];
    assert!(status[status.rfind("<dd").expect("status dd")..].contains("kxed-color-danger"));
    assert!(
        info_html.contains("kxed-infolist-entry-mono"),
        "{info_html}"
    );
    let name_at = info_html.find(">Carol<").expect("display name");
    let id_at = info_html.find(">3<").expect("id");
    assert!(name_at < id_at, "{info_html}");
    crate::fly::ops::tests::assert_csp_subset(&info_html);
}
