use super::*;
use crate::fly::strip_kx_anchors;
use crate::sdui::{
    BoundRowAction, ClosureCtx, Language, MemoryRecords, RenderCtx, RowActionBindings,
    SchemaComponentExt, TableState,
};
use serde_json::json;
use std::sync::Arc;

#[derive(Clone)]
struct TestRoles;

impl MemberRoleOptions for TestRoles {
    const OPTIONS: &'static [(&'static str, Text)] = &[
        ("admin", Text::Plain(std::borrow::Cow::Borrowed("管理员"))),
        ("editor", Text::Plain(std::borrow::Cow::Borrowed("编辑"))),
        ("member", Text::Plain(std::borrow::Cow::Borrowed("成员"))),
    ];
}

struct MemberSelectBindings;

impl RowActionBindings for MemberSelectBindings {
    fn is_allowed(&self, action: &str, record_key: &str) -> bool {
        action == SET_ROLE && record_key == "2"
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
        Some(BoundRowAction::direct(
            format!("$resource.action.{action}"),
            vec![json!(record_key)],
        ))
    }
}

#[tokio::test]
async fn members_with_roles_uses_action_select_claims_set_role_and_disables_self() {
    let rows = vec![
        json!({"id": "1", "username": "alice", "display_name": "Alice", "role": "admin", "disabled": false, "you": true}),
        json!({"id": "2", "username": "bob", "display_name": "Bob", "role": "member", "disabled": false, "you": false}),
    ];
    let mut table_state = TableState::new("members", MemoryRecords::new(rows));
    table_state.load().await;

    let zh = Language::parse("zh-CN").unwrap();
    let page_lang = RenderCtx::new("p", 0).with_locale(zh.locale(), zh.catalog());
    let ctx = ClosureCtx::empty().with_page_language(page_lang);
    let table_view =
        table::<TestRoles>(&table_state).with_row_action_bindings(Arc::new(MemberSelectBindings));
    assert_eq!(table_view.claimed_action_names(), vec![SET_ROLE]);
    let html = strip_kx_anchors(&table_view.render_schema_to_string(&ctx));

    assert!(html.contains("kxed-action-select-badge"), "{html}");
    assert!(html.contains("kxed-action-select-trigger"), "{html}");
    assert!(
        html.contains("data-livecell-click=\"$resource.action.set_role\" data-livecell-params=\"[&quot;2&quot;,&quot;admin&quot;]\""),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-click=\"$resource.action.set_role\" data-livecell-params=\"[&quot;2&quot;,&quot;editor&quot;]\""),
        "{html}"
    );
    crate::fly::ops::tests::assert_csp_subset(&html);
}

#[tokio::test]
async fn members_without_role_options_keeps_badge_column() {
    let rows = vec![
        json!({"id": "2", "username": "bob", "display_name": "Bob", "role": "member", "disabled": false, "you": false}),
    ];
    let mut table_state = TableState::new("members", MemoryRecords::new(rows));
    table_state.load().await;

    let zh = Language::parse("zh-CN").unwrap();
    let page_lang = RenderCtx::new("p", 0).with_locale(zh.locale(), zh.catalog());
    let ctx = ClosureCtx::empty().with_page_language(page_lang);
    let table_view = table::<()>(&table_state);
    assert!(table_view.claimed_action_names().is_empty());
    let html = strip_kx_anchors(&table_view.render_schema_to_string(&ctx));

    assert!(!html.contains("kxed-action-select"), "{html}");
    crate::fly::ops::tests::assert_csp_subset(&html);
}

#[test]
fn members_actions_configure_column_only_select_and_popconfirm_remove() {
    let with_roles = actions::<TestRoles>();
    let names: Vec<&str> = with_roles.iter().map(ResourceAction::name).collect();
    assert_eq!(names, [CHANGE_ROLE, SET_ROLE, REMOVE]);

    let without_roles = actions::<()>();
    let plain_names: Vec<&str> = without_roles.iter().map(ResourceAction::name).collect();
    assert_eq!(plain_names, [CHANGE_ROLE, REMOVE]);

    for (tag, generic) in [
        ("zh-CN", "操作已完成"),
        ("en", "Action completed"),
        ("hi", "Action completed"),
    ] {
        let page = Language::parse(tag).unwrap();
        for list in [actions::<()>(), actions::<TestRoles>()] {
            for action in list {
                let notice = action.success_text(&page);
                assert!(
                    !notice.ends_with("-done"),
                    "{tag} {}: {notice}",
                    action.name()
                );
                assert_ne!(notice, generic, "{tag} {}", action.name());
            }
        }
    }
}
