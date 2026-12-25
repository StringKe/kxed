use super::super::*;
use super::support::{MockContract, MockRunner, record_action};
use crate::fly::resource::actions::header::PageHeader;
use crate::sdui::table::{
    ActionSelectColumn, ActionToggleColumn, BoundRowAction, MemoryRecords, Table, TableState,
};
use crate::sdui::{
    ClosureCtx, Color, OverlayPlacement, RenderCtx, ResourcePage, SchemaComponentExt, SelectOption,
    TextInput, ToggleAction, Viewer,
};
use kxed_view::RenderSsrExt;
use serde_json::json;
use std::collections::BTreeSet;
use std::sync::Arc;

#[tokio::test]
async fn row_action_bindings_checks_allowed_and_visibility_and_resolves_all_modes() {
    let contract = MockContract::default();
    contract.deny_record(2);
    let mut state = ActionState::for_list(vec![
        ResourceAction::new("toggle_active", ActionScope::Record)
            .from_toggle(
                ToggleAction::enable_disable("ignored", "active")
                    .confirm_turn_on("启用？")
                    .confirm_turn_off("停用？"),
            )
            .column_only(),
        ResourceAction::new("archive", ActionScope::Record)
            .configure(|a| a.label("归档"))
            .popconfirm("确认归档？")
            .confirm_description("可恢复")
            .confirm_color(Color::Warning)
            .confirm_placement(OverlayPlacement::End)
            .confirm_label("确认")
            .cancel_label("取消")
            .when_field_eq("status", "draft")
            .run("items.archive"),
        ResourceAction::new("quick_edit", ActionScope::Record)
            .quick_edit([TextInput::make("title")])
            .when_field_in("status", ["draft", "pending"]),
        record_action("ping"),
    ])
    .with_namespace("sub");

    let runner = MockRunner {
        admitted: vec![json!(1)],
        ..MockRunner::default()
    };
    state
        .refresh_rows(
            &contract,
            &Viewer::anonymous(),
            Some(&runner),
            ["1".to_owned(), "2".to_owned()],
        )
        .await
        .unwrap();
    // 故意先在 1 上触发 archive 隐藏、quick_edit 可见；2 被 authorize_action 拒绝。
    state.set_record_values([
        (
            "1".to_owned(),
            json!({"id": 1, "active": true, "status": "pending", "title": "Alpha"}),
        ),
        (
            "2".to_owned(),
            json!({"id": 2, "active": false, "status": "draft", "title": "Beta"}),
        ),
    ]);

    let bindings = state.row_action_bindings();
    assert!(bindings.is_allowed("toggle_active", "1"));
    assert!(!bindings.is_allowed("toggle_active", "2"));
    assert!(!bindings.is_allowed("archive", "1"));
    assert!(!bindings.is_allowed("archive", "2"));
    assert!(bindings.is_allowed("quick_edit", "1"));
    assert!(bindings.is_allowed("ping", "1"));

    let ctx = ClosureCtx::empty();
    match bindings.resolve("toggle_active", "1", &ctx).unwrap() {
        BoundRowAction::Popconfirm {
            action, key, title, ..
        } => {
            assert_eq!(action, "fly_action:sub:toggle_active");
            assert_eq!(key, "fly-action:sub:toggle_active:1");
            assert_eq!(title, "停用？");
        }
        _ => panic!("expected popconfirm for active=true"),
    }
    match bindings.resolve("quick_edit", "1", &ctx).unwrap() {
        BoundRowAction::ModalTrigger {
            action,
            key,
            label,
            modal,
            ..
        } => {
            assert_eq!(action, "fly_action:sub:quick_edit");
            assert_eq!(key, "fly-action:sub:quick_edit:1");
            assert_eq!(label, "Quick edit");
            assert!(modal.fills_from_record());
        }
        _ => panic!("expected modal trigger"),
    }
    match bindings.resolve("ping", "1", &ctx).unwrap() {
        BoundRowAction::Direct {
            action, arguments, ..
        } => {
            assert_eq!(action, "fly_action:sub:ping");
            assert_eq!(arguments, vec![json!("1")]);
        }
        _ => panic!("expected direct action"),
    }
}

#[tokio::test]
async fn table_bridges_action_columns_and_frees_row_action_slots() {
    let contract = MockContract::default();
    let mut state = ActionState::for_list(vec![
        ResourceAction::new("toggle_active", ActionScope::Record).toggle("active"),
        ResourceAction::new("set_status", ActionScope::Record)
            .value_field("status")
            .also_in_row_actions()
            .configure(|a| a.label("改状态")),
        ResourceAction::new("hidden_col", ActionScope::Record)
            .configure(|a| a.label("列专用"))
            .column_only(),
        record_action("extra1"),
        record_action("extra2"),
        record_action("extra3"),
    ])
    .with_namespace("members");

    let rows = vec![json!({"id": 1, "active": false, "status": "open", "title": "A"})];
    state.set_record_values([("1".to_owned(), rows[0].clone())]);
    state
        .refresh_rows(&contract, &Viewer::anonymous(), None, ["1".to_owned()])
        .await
        .unwrap();

    let mut table_state = TableState::new("members", Arc::new(MemoryRecords::new(rows)));
    table_state.load().await;
    let table = Table::make(&table_state)
        .column(
            ActionToggleColumn::make("active")
                .action("toggle_active")
                .confirm_on("确认启用？"),
        )
        .column(
            ActionSelectColumn::make("status")
                .options([
                    SelectOption::new("open", "开启"),
                    SelectOption::new("closed", "关闭"),
                ])
                .action("set_status"),
        );
    let table = state.table(table, "id", Vec::new, Vec::new(), None);
    let html = table.render_schema_to_string(&ClosureCtx::empty());

    assert!(
        html.contains("data-livecell-click=\"fly_action:members:set_status\""),
        "{html}"
    );
    assert!(html.contains("确认启用？"), "{html}");
    assert!(html.contains("改状态"), "{html}");
    assert!(!html.contains("列专用"), "{html}");
    // toggle_active 被列认领并从行尾剔除，因此 extra1..extra3 + 改状态（共 4 个）里前两个平铺而不是被 toggle 挤掉。
    let row_actions_idx = html.find("class=\"kxed-table-row-actions\"").unwrap();
    let more_idx = html.find("id=\"kxed-menu-row-1\"").unwrap();
    let before_menu = &html[row_actions_idx..more_idx];
    assert!(before_menu.contains("改状态"), "{before_menu}");
    assert!(before_menu.contains("extra1"), "{before_menu}");
    assert!(!before_menu.contains("toggle_active"), "{before_menu}");
}

#[tokio::test]
async fn table_with_claimed_omits_row_action_column_when_all_actions_claimed() {
    let contract = MockContract::default();
    let mut state = ActionState::for_list(vec![
        ResourceAction::new("toggle_active", ActionScope::Record).toggle("active"),
        ResourceAction::new("edit_col", ActionScope::Record)
            .configure(|a| a.label("edit_col"))
            .column_only(),
    ]);
    state
        .refresh_rows(&contract, &Viewer::anonymous(), None, ["1".to_owned()])
        .await
        .unwrap();
    let mut table_state = TableState::new(
        "t",
        Arc::new(MemoryRecords::new(vec![json!({"id": 1, "active": true})])),
    );
    table_state.load().await;
    let claimed = BTreeSet::from(["toggle_active".to_owned()]);
    let table = state.table_with_claimed(
        Table::make(&table_state),
        "id",
        Vec::new,
        Vec::new(),
        None,
        &claimed,
    );
    let html = table.render_schema_to_string(&ClosureCtx::empty());
    assert!(!html.contains("kxed-table-fixed-end"), "{html}");

    // PageHeader 仍然保留非开关的 column_only 动作。
    let rec = json!({"id": 1, "active": true});
    let page = state.page(
        ResourcePage::make("T"),
        Some(("1", &rec)),
        PageHeader::default(),
    );
    let page_html = page
        .render(RenderCtx::new("test", 0), "")
        .render_to_string();
    assert!(page_html.contains("edit_col"), "{page_html}");
}

#[tokio::test]
async fn a_toggle_without_its_own_confirm_keeps_the_action_popconfirm() {
    let contract = MockContract::default();
    let mut state = ActionState::for_list(vec![
        ResourceAction::new("enable", ActionScope::Record)
            .toggle("enabled")
            .popconfirm("切换？"),
    ])
    .with_namespace("rules");
    state
        .refresh_rows(&contract, &Viewer::anonymous(), None, ["1".to_owned()])
        .await
        .unwrap();
    state.set_record_values([("1".to_owned(), json!({"id": 1, "enabled": true}))]);
    let bound = state
        .row_action_bindings()
        .resolve("enable", "1", &ClosureCtx::empty())
        .unwrap();
    // 没写 confirm_color，动作也没设颜色，确认键用主色而不是红色。
    assert!(
        matches!(
            bound,
            BoundRowAction::Popconfirm {
                confirm_color: Color::Primary,
                ..
            }
        ),
        "toggle popconfirm should default to a primary confirm"
    );
}

#[test]
fn the_confirm_button_follows_warning_colors_and_falls_back_to_primary() {
    use super::super::builders::confirm_color_for;
    for (action, confirm) in [
        (Color::Danger, Color::Danger),
        (Color::Warning, Color::Warning),
        (Color::Success, Color::Success),
        (Color::Gray, Color::Primary),
        (Color::Info, Color::Primary),
    ] {
        assert_eq!(confirm_color_for(action), confirm);
    }
}

#[tokio::test]
async fn toggle_confirm_passes_placement_labels_and_resource_action_shortcuts() {
    let contract = MockContract::default();
    let mut state = ActionState::for_list(vec![
        ResourceAction::new("publish", ActionScope::Record)
            .toggle("published")
            .confirm_turn_on("确认发布？")
            .confirm_turn_on_description("发布后全站可见")
            .confirm_turn_on_color(Color::Success)
            .confirm_turn_off("确认下线？")
            .confirm_turn_off_description("下线后立即不可访问")
            .confirm_turn_off_color(Color::Danger)
            .configure_toggle(|t| {
                t.popconfirm_placement(OverlayPlacement::End)
                    .confirm_turn_on_label("立即发布")
                    .cancel_turn_on_label("先不发")
                    .confirm_turn_off_label("立即下线")
                    .cancel_turn_off_label("保留")
            }),
    ]);
    state
        .refresh_rows(
            &contract,
            &Viewer::anonymous(),
            None,
            ["1".to_owned(), "2".to_owned()],
        )
        .await
        .unwrap();
    state.set_record_values([
        ("1".to_owned(), json!({"id": 1, "published": false})),
        ("2".to_owned(), json!({"id": 2, "published": true})),
    ]);
    let bindings = state.row_action_bindings();
    let ctx = ClosureCtx::empty();

    match bindings.resolve("publish", "1", &ctx).unwrap() {
        BoundRowAction::Popconfirm {
            title,
            description,
            confirm_label,
            cancel_label,
            confirm_color,
            placement,
            ..
        } => {
            assert_eq!(title, "确认发布？");
            assert_eq!(description.as_deref(), Some("发布后全站可见"));
            assert_eq!(confirm_label.as_deref(), Some("立即发布"));
            assert_eq!(cancel_label.as_deref(), Some("先不发"));
            assert_eq!(confirm_color, Color::Success);
            assert_eq!(placement, OverlayPlacement::End);
        }
        _ => panic!("expected popconfirm for turn_on"),
    }

    match bindings.resolve("publish", "2", &ctx).unwrap() {
        BoundRowAction::Popconfirm {
            title,
            description,
            confirm_label,
            cancel_label,
            confirm_color,
            placement,
            ..
        } => {
            assert_eq!(title, "确认下线？");
            assert_eq!(description.as_deref(), Some("下线后立即不可访问"));
            assert_eq!(confirm_label.as_deref(), Some("立即下线"));
            assert_eq!(cancel_label.as_deref(), Some("保留"));
            assert_eq!(confirm_color, Color::Danger);
            assert_eq!(placement, OverlayPlacement::End);
        }
        _ => panic!("expected popconfirm for turn_off"),
    }
}
