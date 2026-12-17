use super::*;
use crate::fly::strip_kx_anchors;
use crate::sdui::{
    BoundRowAction, ClosureCtx, Language, MemoryRecords, Modal, RenderCtx, RenderOperation,
    RowActionBindings, SchemaComponent, SchemaComponentExt, TableState, TextInput, Viewer,
};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;

struct UserActionBindings;

impl RowActionBindings for UserActionBindings {
    fn is_allowed(&self, action: &str, record_key: &str) -> bool {
        matches!((action, record_key), (DISABLE, "2") | (ENABLE, "3"))
    }

    fn resolve(
        &self,
        action: &str,
        record_key: &str,
        _ctx: &ClosureCtx<'_>,
    ) -> Option<BoundRowAction> {
        if !self.is_allowed(action, record_key) {
            return None;
        }
        let modal = match action {
            DISABLE => Modal::make("停用这个用户？")
                .color(Color::Danger)
                .schema([TextInput::make("current_password").password()]),
            ENABLE => Modal::make("启用这个用户？"),
            _ => return None,
        };
        Some(BoundRowAction::modal(
            format!("$resource.action.{action}"),
            format!("fly-action:{action}:{record_key}"),
            modal,
            vec![json!(record_key)],
        ))
    }
}

#[tokio::test]
async fn users_table_uses_action_toggle_with_modals_disables_self_and_renders_infolist() {
    let rows = vec![
        json!({"id": "1", "username": "alice", "display_name": "Alice", "disabled": false, "totp_enabled": false, "you": true}),
        json!({"id": "2", "username": "bob", "display_name": "Bob", "disabled": false, "totp_enabled": false, "you": false}),
        json!({"id": "3", "username": "carol", "display_name": "Carol", "disabled": true, "totp_enabled": false, "you": false}),
    ];
    let mut table_state = TableState::new("users", MemoryRecords::new(rows.clone()));
    table_state.load().await;

    let zh = Language::parse("zh-CN").unwrap();
    let page_lang = RenderCtx::new("p", 0).with_locale(zh.locale(), zh.catalog());
    let open = crate::sdui::actions::modal_testing::open_state(&[
        &format!("fly-action:{DISABLE}:2"),
        &format!("fly-action:{ENABLE}:3"),
    ]);
    let no_errors = BTreeMap::new();
    let anonymous = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(
        &no_errors,
        &open,
        &anonymous,
        RenderOperation::Direct,
        false,
    )
    .with_page_language(page_lang);
    let table_view = table(&table_state).with_row_action_bindings(Arc::new(UserActionBindings));
    assert_eq!(table_view.claimed_action_names(), vec![ENABLE, DISABLE]);
    let html = strip_kx_anchors(&table_view.render_schema_to_string(&ctx));

    assert!(html.contains("kxed-action-toggle"), "{html}");
    assert!(html.contains("aria-disabled=\"true\""), "{html}");
    assert!(html.contains("停用这个用户？"), "{html}");
    assert!(html.contains("启用这个用户？"), "{html}");
    assert!(html.contains("current_password"), "{html}");
    crate::fly::ops::tests::assert_csp_subset(&html);

    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let info_ctx =
        ClosureCtx::for_render(&errors, &rows[2], &viewer, RenderOperation::Direct, false)
            .with_language(zh.locale(), zh.catalog());
    let mut buf = crate::HtmlBuffer::new();
    let mut assets = crate::AssetCollector::new();
    let mut sink = crate::RenderSink::new(&mut buf, &mut assets);
    infolist(&rows[2]).render_schema(&info_ctx, &mut sink);
    let info_html = strip_kx_anchors(&buf.into_string());
    assert!(info_html.contains("已停用"), "{info_html}");
    crate::fly::ops::tests::assert_csp_subset(&info_html);
}
