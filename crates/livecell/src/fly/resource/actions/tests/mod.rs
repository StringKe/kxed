mod also_bulk_preview;
mod bindings;
mod execution;
mod modal_async_options;
mod modal_record;
mod preview;
mod preview_none_and_summary;
mod support;

use super::*;
use crate::sdui::{
    ClosureCtx, Color, Language, OverlayPlacement, Popconfirm, ResourcePage, Text, TextInput,
    ToggleAction, Viewer,
};
use kxed_view::RenderSsrExt;
use serde_json::json;

/// 设了成功通知时写出对象与结果，目录 key 按页面语言取 Fly 内置文案，字面文案原样显示；没设时是通用文案。
#[test]
fn the_success_notification_names_the_result() {
    let (en, zh) = (
        Language::parse("en").unwrap(),
        Language::parse("zh-CN").unwrap(),
    );
    let plain = ResourceAction::new("archive", ActionScope::Record);
    assert_eq!(plain.success_text(&en), "Action completed");
    assert_eq!(plain.success_text(&zh), "操作已完成");
    let named = plain
        .clone()
        .success_notification(Text::msg("fly-users-disable-done"));
    assert_eq!(named.success_text(&zh), "已停用用户");
    assert_eq!(named.success_text(&en), "User disabled");
    let literal = plain.success_notification("Archived");
    assert_eq!(literal.success_text(&zh), "Archived");
}

#[test]
fn quick_builders_support_popconfirm_toggle_quick_edit_and_visibility() {
    let pop = ResourceAction::new("archive", ActionScope::Record)
        .popconfirm("确认归档？")
        .confirm_description("归档后不可编辑")
        .confirm_color(Color::Warning)
        .confirm_placement(OverlayPlacement::End)
        .confirm_label("立即归档")
        .cancel_label("再想想");
    assert!(pop.popconfirm.is_some());

    let custom_pop = ResourceAction::new("freeze", ActionScope::Record)
        .popconfirm_with(Popconfirm::make("freeze").title("冻结？"));
    assert!(custom_pop.custom_popconfirm.is_some());

    let quick = ResourceAction::new("quick_edit", ActionScope::Record)
        .quick_edit([TextInput::make("title").required()])
        .column_only();
    assert!(quick.fills_from_record());
    assert!(quick.column_only);
    assert!(quick.effective_modal().is_some());

    let toggled = ResourceAction::new("toggle_active", ActionScope::Record)
        .from_toggle(ToggleAction::enable_disable("ignored", "active"))
        .configure_toggle(|t| t.turn_on_success("已启用").turn_off_success("已停用"))
        .value_field("is_active")
        .also_in_row_actions();
    assert!(toggled.toggle.is_some());
    assert_eq!(toggled.value_field.as_deref(), Some("is_active"));
    assert!(toggled.also_in_row_actions);

    let pred = ResourceAction::new("approve", ActionScope::Record)
        .when_field_eq("status", "pending")
        .when_field_in("kind", ["normal", "vip"])
        .hidden_if(|ctx| ctx.get("locked") == Some(&json!(true)));
    let ok_rec = json!({"status": "pending", "kind": "vip", "locked": false});
    let bad_rec = json!({"status": "pending", "kind": "vip", "locked": true});
    assert!(pred.is_visible_in(&ClosureCtx::empty().for_record(&ok_rec).with_record(&ok_rec)));
    assert!(
        !pred.is_visible_in(
            &ClosureCtx::empty()
                .for_record(&bad_rec)
                .with_record(&bad_rec)
        )
    );
}

#[tokio::test]
async fn page_header_keeps_column_only_renders_popconfirm_and_respects_namespace_and_visibility() {
    let contract = support::MockContract::default();
    let mut state = ActionState::new(vec![
        ResourceAction::new("archive", ActionScope::Record)
            .configure(|a| a.label("归档"))
            .popconfirm("确认归档这条记录？")
            .confirm_description("归档后移入只读库")
            .column_only(),
        ResourceAction::new("approve", ActionScope::Record)
            .configure(|a| a.label("审批"))
            .when_field_eq("status", "pending"),
    ])
    .with_namespace("orders");
    let record = json!({"id": "1", "status": "approved"});
    state.set_record_values([("1".to_owned(), record.clone())]);
    state
        .refresh(
            &contract,
            &Viewer::anonymous(),
            None,
            ["1".to_owned()],
            false,
        )
        .await
        .unwrap();

    let page = state.page(
        ResourcePage::make("Order"),
        Some(("1", &record)),
        PageHeader::default(),
    );
    let html = page
        .render(crate::sdui::RenderCtx::new("test", 0), "")
        .render_to_string();
    assert!(html.contains("归档"), "{html}");
    assert!(html.contains("确认归档这条记录？"), "{html}");
    assert!(html.contains("归档后移入只读库"), "{html}");
    assert!(html.contains("fly_action:orders:archive"), "{html}");
    assert!(!html.contains("审批"), "{html}");
}
