use super::support::Render;
use crate::sdui::actions::modal_testing::open_state;
use crate::sdui::actions::Modal;
use crate::sdui::overlay::OverlayPlacement;
use crate::sdui::table::records::MemoryRecords;
use crate::sdui::table::state::TableState;
use crate::sdui::table::{
    ActionSelectColumn, ActionToggleColumn, BoundRowAction, RowActionBindings, Table, TableColumn,
};
use crate::sdui::{ClosureCtx, Color, Schema, SchemaComponentExt, SelectOption, TextInput};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

struct MockBindings {
    allowed: BTreeSet<(String, String)>,
    modes: BTreeMap<String, BoundRowAction>,
}

impl MockBindings {
    fn new() -> Self {
        Self {
            allowed: BTreeSet::new(),
            modes: BTreeMap::new(),
        }
    }

    fn allow(mut self, action: &str, key: &str) -> Self {
        self.allowed.insert((action.to_string(), key.to_string()));
        self
    }

    fn bind(mut self, action: &str, mode: BoundRowAction) -> Self {
        self.modes.insert(action.to_string(), mode);
        self
    }
}

impl RowActionBindings for MockBindings {
    fn is_allowed(&self, action: &str, record_key: &str) -> bool {
        self.allowed
            .contains(&(action.to_string(), record_key.to_string()))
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
        Some(match self.modes.get(action)? {
            BoundRowAction::Direct {
                action,
                metadata,
                procedure,
                ..
            } => BoundRowAction::Direct {
                action: action.clone(),
                arguments: vec![json!(record_key)],
                metadata: metadata.clone(),
                procedure: *procedure,
            },
            BoundRowAction::Popconfirm {
                action,
                key,
                metadata,
                title,
                description,
                confirm_label,
                cancel_label,
                confirm_color,
                placement,
                procedure,
                ..
            } => BoundRowAction::Popconfirm {
                action: action.clone(),
                key: format!("{key}:{record_key}"),
                arguments: vec![json!(record_key)],
                metadata: metadata.clone(),
                title: title.clone(),
                description: description.clone(),
                confirm_label: confirm_label.clone(),
                cancel_label: cancel_label.clone(),
                confirm_color: *confirm_color,
                placement: *placement,
                procedure: *procedure,
            },
            BoundRowAction::ModalTrigger {
                action,
                key,
                metadata,
                label,
                color,
                modal,
                procedure,
                ..
            } => BoundRowAction::ModalTrigger {
                action: action.clone(),
                key: format!("{key}:{record_key}"),
                arguments: vec![json!(record_key)],
                metadata: metadata.clone(),
                label: label.clone(),
                color: *color,
                modal: modal.clone(),
                procedure: *procedure,
            },
        })
    }
}

#[tokio::test]
async fn multiple_toggle_columns_on_same_row_keep_distinct_keys_and_popconfirm_ids() {
    let rows = vec![json!({"id": 1, "active": false, "featured": false})];
    let mut state = TableState::new("items", Arc::new(MemoryRecords::new(rows)));
    state.load().await;
    let html = Table::make(&state)
        .column(
            ActionToggleColumn::make("active")
                .action("toggle_active")
                .confirm_on("Enable item?"),
        )
        .column(
            ActionToggleColumn::make("featured")
                .action("toggle_featured")
                .confirm_on("Feature item?"),
        )
        .render_schema_to_string(&Render::empty().ctx());

    crate::sdui::csp_subset::assert_csp_subset(&html);
    assert!(
        html.contains("data-livecell-key=\"action-toggle:active:toggle_active:1\""),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-key=\"action-toggle:featured:toggle_featured:1\""),
        "{html}"
    );
    assert!(
        html.contains("id=\"kxed-popconfirm-action-toggle_active_toggle_active_1\""),
        "{html}"
    );
    assert!(
        html.contains("id=\"kxed-popconfirm-action-toggle_featured_toggle_featured_1\""),
        "{html}"
    );
    assert!(!html.contains("<input type=\"checkbox\""), "{html}");
    assert_eq!(html.matches("role=\"switch\"").count(), 2);
}

#[tokio::test]
async fn toggle_column_supports_on_value_state_using_and_directional_rules() {
    let rows = vec![
        json!({"id": 1, "sale": "on_sale", "score": 90}),
        json!({"id": 2, "sale": "off_shelf", "score": 10}),
    ];
    let mut state = TableState::new("items", Arc::new(MemoryRecords::new(rows)));
    state.load().await;
    let html = Table::make(&state)
        .column(
            ActionToggleColumn::make("sale")
                .on_value("on_sale")
                .on_action("put_on_sale")
                .off_action("take_off_shelf")
                .on_label("在售")
                .off_label("下架")
                .confirm_off("确认下架？")
                .confirm_off_description("下架后前台不可见")
                .confirm_off_color(Color::Warning)
                .confirm_placement(OverlayPlacement::End),
        )
        .column(
            ActionToggleColumn::make("score")
                .state_using(|ctx| ctx.get("score").and_then(|v| v.as_i64()).unwrap_or(0) >= 60)
                .action("toggle_pass")
                .without_labels()
                .disabled_when_off(),
        )
        .render_schema_to_string(&Render::empty().ctx());

    crate::sdui::csp_subset::assert_csp_subset(&html);
    // 第1行开启态走 off_action 且触发单向确认；第2行关闭态直接走 on_action。
    assert!(
        html.contains("data-livecell-key=\"action-toggle:sale:take_off_shelf:1\""),
        "{html}"
    );
    assert!(html.contains("确认下架？"));
    assert!(html.contains("下架后前台不可见"));
    assert!(html.contains("kxed-color-warning"));
    assert!(html.contains("data-placement=\"end\""));
    assert!(
        html.contains("data-livecell-key=\"action-toggle:sale:put_on_sale:2\""),
        "{html}"
    );
    assert!(html.contains("data-livecell-click=\"put_on_sale\""));
    assert!(html.contains(">在售</span>"));
    assert!(html.contains(">下架</span>"));

    // 行内开关的可访问名带上行标题（首个数据列的文本），多行之间不再重名。
    assert!(html.contains("aria-label=\"Score: on_sale\""), "{html}");
    // 第2行 score 关闭且配置了 disabled_when_off，渲染禁用开关。
    let row2_score_disabled = html
        .split("<button ")
        .find(|tag| {
            tag.contains("aria-label=\"Score: off_shelf\"")
                && tag.contains("aria-checked=\"false\"")
        })
        .expect("row 2 score switch");
    assert!(row2_score_disabled.contains("disabled"));
    assert!(row2_score_disabled.contains("aria-disabled=\"true\""));
    assert!(!row2_score_disabled.contains("data-livecell-click"));
}

#[tokio::test]
async fn toggle_column_honors_bindings_authorization_and_all_three_modes() {
    let modal = Modal::make("下架原因")
        .fill_from_record()
        .schema(Schema::new().component(TextInput::make("reason")));
    let bindings = Arc::new(
        MockBindings::new()
            .allow("direct_act", "1")
            .allow("pop_act", "1")
            .allow("modal_act", "1")
            .bind("direct_act", BoundRowAction::direct("direct_act", vec![]))
            .bind(
                "pop_act",
                BoundRowAction::popconfirm("pop_act", "p", "确认切换？", vec![])
                    .description("来自绑定确认")
                    .confirm_color(Color::Danger)
                    .placement(OverlayPlacement::Start),
            )
            .bind(
                "modal_act",
                BoundRowAction::modal("modal_act", "m", modal, vec![])
                    .label("填写原因")
                    .color(Color::Primary),
            ),
    );
    let rows = vec![
        json!({"id": 1, "a": false, "b": false, "c": false, "reason": "库存不足"}),
        json!({"id": 2, "a": false, "b": false, "c": false, "reason": "禁止泄露"}),
    ];
    let mut state = TableState::new("items", Arc::new(MemoryRecords::new(rows)));
    state.load().await;
    let html = Table::make(&state)
        .with_row_action_bindings(bindings)
        .column(ActionToggleColumn::make("a").action("direct_act"))
        .column(ActionToggleColumn::make("b").action("pop_act"))
        .column(ActionToggleColumn::make("c").action("modal_act"))
        .render_schema_to_string(&Render::new(open_state(&["m:1", "m:2"])).ctx());

    crate::sdui::csp_subset::assert_csp_subset(&html);
    assert!(html.contains("data-livecell-click=\"direct_act\""));
    assert!(html.contains("确认切换？"));
    assert!(html.contains("来自绑定确认"));
    // ModalTrigger 使用记录上下文预填，第1行有权限包含「库存不足」，第2行无权被禁用。
    assert!(html.contains("role=\"dialog\""));
    assert!(html.contains("value=\"库存不足\""), "{html}");
    assert!(!html.contains("禁止泄露"), "{html}");

    let row2_a = html
        .split("<button ")
        .filter(|tag| tag.contains("aria-label=\"A\""))
        .nth(1)
        .expect("row 2 switch A");
    assert!(row2_a.contains("disabled"));
    assert!(row2_a.contains("aria-disabled=\"true\""));
    assert!(!row2_a.contains("data-livecell-click"));
}

#[tokio::test]
async fn toggle_column_disabled_when_on_disables_active_switch() {
    let rows = vec![json!({"id": 1, "locked": true})];
    let mut state = TableState::new("items", Arc::new(MemoryRecords::new(rows)));
    state.load().await;
    let html = Table::make(&state)
        .column(
            ActionToggleColumn::make("locked")
                .action("unlock")
                .disabled_when_on(),
        )
        .render_schema_to_string(&Render::empty().ctx());
    let switch = html
        .split("<button ")
        .find(|t| t.contains("role=\"switch\""))
        .unwrap();
    assert!(switch.contains("aria-checked=\"true\""));
    assert!(switch.contains("disabled"));
    assert!(switch.contains("aria-disabled=\"true\""));
}

#[tokio::test]
async fn select_column_filters_current_value_unauthorized_and_degrades_to_badge() {
    let modal = Modal::make("驳回说明")
        .fill_from_record()
        .schema(Schema::new().component(TextInput::make("note")));
    let bindings = Arc::new(
        MockBindings::new()
            .allow("approve", "1")
            .allow("reject", "1")
            .allow("archive", "1")
            .bind("approve", BoundRowAction::direct("approve", vec![]))
            .bind(
                "reject",
                BoundRowAction::modal("reject", "rej", modal, vec![]),
            )
            .bind(
                "archive",
                BoundRowAction::popconfirm("archive", "arch", "确认归档？", vec![])
                    .confirm_color(Color::Danger),
            ),
    );
    let rows = vec![
        json!({"id": 1, "status": "pending", "note": "格式有误"}),
        json!({"id": 2, "status": "approved", "note": "不应渲染"}),
    ];
    let mut state = TableState::new("orders", Arc::new(MemoryRecords::new(rows)));
    state.load().await;
    let html = Table::make(&state)
        .with_row_action_bindings(bindings)
        .column(
            ActionSelectColumn::make("status")
                .options([
                    SelectOption::new("pending", "待审核"),
                    SelectOption::new("approved", "已通过"),
                    SelectOption::new("rejected", "已驳回"),
                    SelectOption::new("archived", "已归档"),
                ])
                .colors([
                    ("pending", Color::Warning),
                    ("approved", Color::Success),
                    ("rejected", Color::Danger),
                ])
                .action_for("approved", "approve")
                .action_for("rejected", "reject")
                .action_for("archived", "archive"),
        )
        .render_schema_to_string(&Render::new(open_state(&["rej:1", "rej:2"])).ctx());

    crate::sdui::csp_subset::assert_csp_subset(&html);
    assert!(html.contains("kxed-overlay-anchor kxed-action-select"));
    assert_eq!(html.matches("class=\"kxed-menu\"").count(), 1, "{html}");
    // 可编辑触发键带「列名: 当前值」的可访问名与 menu 语义，light 药丸底色标出它是可点的状态。
    assert!(html.contains("aria-label=\"Status: 待审核\""), "{html}");
    assert!(html.contains("aria-haspopup=\"menu\""), "{html}");
    assert!(html.contains("kxed-button-light"), "{html}");
    // 第1行过滤掉当前值 pending，菜单内保留 approved/rejected/archived 且包含 Modal 与 Popconfirm。
    assert!(html.contains("data-livecell-click=\"approve\""));
    assert!(html.contains("value=\"格式有误\""));
    assert!(html.contains("确认归档？"));
    assert!(!html.contains("role=\"menuitem\">待审核"), "{html}");
    // 第2行无任何授权动作，降级为只读彩色徽章，不渲染下拉与敏感备注。
    assert!(html.contains("kxed-badge kxed-action-select-badge kxed-color-success"));
    assert!(html.contains(">已通过</span>"));
    assert!(!html.contains("不应渲染"));
}

#[tokio::test]
async fn select_column_supports_single_action_confirm_for_disabled_and_dynamic_options() {
    let rows = vec![
        json!({"id": 1, "status": "open", "can_close": true}),
        json!({"id": 2, "status": "closed", "can_close": false}),
    ];
    let mut state = TableState::new("tickets", Arc::new(MemoryRecords::new(rows)));
    state.load().await;
    let html = Table::make(&state)
        .column(
            ActionSelectColumn::make("status")
                .options_with(|ctx| {
                    let mut opts = vec![SelectOption::new("open", "开启")];
                    if ctx.get("can_close").and_then(|v| v.as_bool()) == Some(true) {
                        opts.push(SelectOption::new("closed", "关闭"));
                    }
                    opts
                })
                .color_for("open", Color::Primary)
                .color_for("closed", Color::Gray)
                .action("set_status")
                .confirm_for("closed", "确认关闭工单？")
                .confirm_for_description("closed", "关闭后需主管重新打开")
                .confirm_for_color("closed", Color::Danger)
                .disabled_if(|ctx: &ClosureCtx<'_>| ctx.get("id") == Some(&json!(2))),
        )
        .render_schema_to_string(&Render::empty().ctx());

    crate::sdui::csp_subset::assert_csp_subset(&html);
    assert!(html.contains("确认关闭工单？"));
    assert!(html.contains("关闭后需主管重新打开"));
    assert!(html.contains("data-livecell-click=\"set_status\""));
    assert_eq!(html.matches("class=\"kxed-menu\"").count(), 1, "{html}");
    assert!(html.contains("kxed-badge kxed-action-select-badge kxed-color-gray"));
}

#[tokio::test]
async fn claimed_actions_collects_and_deduplicates_all_registered_names() {
    let toggle = ActionToggleColumn::make("active")
        .on_action("enable")
        .off_action("disable")
        .action("toggle");
    assert_eq!(
        toggle.claimed_actions(),
        vec!["toggle", "enable", "disable"]
    );

    let select = ActionSelectColumn::make("status")
        .action_for("a", "act_a")
        .action_for("b", "act_b")
        .action("act_a");
    assert_eq!(select.claimed_actions(), vec!["act_a", "act_b"]);

    let state = TableState::new("t", Arc::new(MemoryRecords::new(Vec::new())));
    let table = Table::make(&state).column(toggle).column(select);
    assert_eq!(
        table.claimed_action_names(),
        vec!["toggle", "enable", "disable", "act_a", "act_b"]
    );
}

#[tokio::test]
async fn bindings_preserve_modal_key_and_forward_select_value() {
    let modal = Modal::make("停用说明").schema(Schema::new().component(TextInput::make("reason")));
    let bindings = Arc::new(
        MockBindings::new()
            .allow("disable", "1")
            .allow("set_status", "1")
            .bind(
                "disable",
                BoundRowAction::modal(
                    "fly_action:members:disable",
                    "row-modal-key-1",
                    modal,
                    vec![json!("1")],
                ),
            )
            .bind(
                "set_status",
                BoundRowAction::direct("fly_action:members:set_status", vec![json!("1")]),
            ),
    );
    let rows = vec![json!({"id": 1, "active": true, "status": "open"})];
    let mut state = TableState::new("m", Arc::new(MemoryRecords::new(rows)));
    state.load().await;
    let html = Table::make(&state)
        .with_row_action_bindings(bindings)
        .column(ActionToggleColumn::make("active").action("disable"))
        .column(
            ActionSelectColumn::make("status")
                .options([
                    SelectOption::new("open", "开启"),
                    SelectOption::new("closed", "关闭"),
                ])
                .action("set_status"),
        )
        .render_schema_to_string(&Render::empty().ctx());

    crate::sdui::csp_subset::assert_csp_subset(&html);
    assert!(
        html.contains("data-livecell-key=\"action-toggle:active:fly_action:members:disable:1\"")
    );
    assert!(html.contains("row-modal-key-1"));
    assert!(
        html.contains("[\"1\",\"closed\"]") || html.contains("[&quot;1&quot;,&quot;closed&quot;]"),
        "{html}"
    );
}
