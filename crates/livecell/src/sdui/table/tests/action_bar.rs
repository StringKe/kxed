//! Table 的批量操作条：只在选中非空时出现，全选发整页意图，清除选择经 `handle_event` 后集合为空，批量动作按选中数禁用或先弹确认。

use super::support::{Render, update, users};
use crate::sdui::table::{
    ActionSelectColumn, ColumnOption, NumberInputColumn, SelectColumn, Table, TextColumn,
    TextInputColumn, ToggleColumn,
};
use crate::sdui::{Action, ActionBarPosition, ClosureCtx, Color, SchemaComponentExt, SelectOption};
use serde_json::{Value, json};

fn tag_around<'a>(html: &'a str, needle: &str) -> &'a str {
    let at = html.find(needle).expect("needle is rendered");
    let start = html[..at].rfind('<').expect("tag start");
    let end = at + html[at..].find('>').expect("tag end");
    &html[start..end]
}

fn table(state: &crate::sdui::table::TableState) -> Table {
    Table::make(state)
        .column(TextColumn::make("name"))
        .selectable()
        .bulk_actions([
            Action::make("merge")
                .label("Merge")
                .disabled_if(|ctx: &ClosureCtx<'_>| {
                    ctx.get("count").and_then(Value::as_u64).unwrap_or(0) < 2
                }),
            Action::make("purge")
                .label("Purge")
                .color(Color::Danger)
                .requires_confirmation(),
        ])
}

fn render(table: Table, store: Value) -> String {
    let context = Render::new(store);
    table.render_schema_to_string(&context.ctx())
}

#[tokio::test]
async fn an_empty_selection_renders_no_action_bar() {
    let state = users(2).await;
    let html = render(table(&state), json!({}));
    assert!(!html.contains("kxed-action-bar"));
    assert!(!html.contains("data-livecell-click=\"merge\""));
}

#[tokio::test]
async fn the_bar_announces_the_count_and_selects_the_page_by_intent() {
    let state = users(2).await;
    let label = |ctx: &ClosureCtx<'_>| {
        let count = crate::sdui::cell_text(ctx.get("count"));
        format!(
            "{count} of {} chosen",
            crate::sdui::cell_text(ctx.get("available"))
        )
    };
    let html = render(
        table(&state)
            .selected_count_label(label)
            .action_bar_position(ActionBarPosition::Top),
        json!({"$table": {"users": {"selected": ["1"]}}}),
    );
    assert!(tag_around(&html, "class=\"kxed-action-bar").contains("role=\"group\""));
    assert!(tag_around(&html, "kxed-action-bar-count").contains("data-kxed-say=\"\""));
    assert!(tag_around(&html, "kxed-table-wrap").contains("data-kxed-results="));
    assert!(html.contains("><!--kx:t-->1 of 2 chosen<!--/kx:t--></span>"));
    let bar = &html[html.find("class=\"kxed-action-bar").expect("bar")..];
    let target = "data-livecell-update=\"field:$table.users.selected\"";
    assert!(bar.contains(&format!(
        "{target} data-livecell-update-value=\"{{&quot;$page&quot;:true}}\""
    )));
    assert!(bar.contains(&format!("{target} data-livecell-update-value=\"[]\"")));
    let top = html.find("kxed-action-bar-top").expect("inline bar");
    assert!(top < html.find("kxed-table-scroll").expect("scroll region"));

    let full = render(
        table(&state),
        json!({"$table": {"users": {"selected": ["1", "2"]}}}),
    );
    let bar = &full[full.find("class=\"kxed-action-bar").expect("bar")..];
    assert!(!bar.contains("{&quot;$page&quot;:true}"));
}

/// 可编辑下拉、输入列与 `ActionSelectColumn` 和开关同一口径：有选中行时停用，但服务端复核照常放行。
#[tokio::test]
async fn a_selection_locks_select_and_input_columns_without_rejecting_edits() {
    let state = users(1).await;
    let table = || {
        Table::make(&state)
            .column(SelectColumn::make("level").options([ColumnOption::new("a", "A")]))
            .column(TextInputColumn::make("note"))
            .column(NumberInputColumn::make("rank"))
            .column(
                ActionSelectColumn::make("role")
                    .options([SelectOption::new("a", "A")])
                    .action_for("a", "set_role"),
            )
            .selectable()
    };
    let disabled_inputs = |html: &str, kind: &str| {
        html.split("<input")
            .skip(1)
            .map(|tag| &tag[..tag.find('>').expect("tag end")])
            .any(|tag| tag.contains(kind) && tag.contains(" disabled"))
    };
    let kinds = ["data-kxed-select-input", "type=\"text\"", "type=\"number\""];

    let idle = render(table(), json!({}));
    assert!(kinds.iter().all(|kind| !disabled_inputs(&idle, kind)));
    assert!(idle.contains("kxed-action-select-trigger"));

    let picked = json!({"$table": {"users": {"selected": ["1"]}}});
    let html = render(table(), picked.clone());
    assert!(kinds.iter().all(|kind| disabled_inputs(&html, kind)));
    assert!(!html.contains("kxed-action-select-trigger"));
    // 降级成徽章后外壳还在，浏览器靠它认出这一格不能整行跳转。
    assert!(html.contains("class=\"kxed-action-select\""), "{html}");

    let context = Render::new(picked);
    let target = "field:$table.users.$edit.note:1";
    let edit = table().edit(&context.ctx(), &update(target, json!("x")));
    assert!(edit.is_some(), "选中行只改呈现");
}

/// 有选中行时只留批量操作：每一行的行内操作整组 `inert`，点一下即写入的开关禁用；缺省文案写明范围是本页。
#[tokio::test]
async fn a_selection_is_page_scoped_and_locks_every_row_control() {
    let state = users(2).await;
    let table = || {
        Table::make(&state)
            .column(TextColumn::make("name"))
            .column(ToggleColumn::make("active"))
            .selectable()
            .row_actions([Action::make("edit").label("Edit")])
    };
    let switches = |html: &str| -> Vec<bool> {
        html.split("<input")
            .filter(|tag| tag.contains("role=\"switch\""))
            .map(|tag| tag[..tag.find('>').expect("tag end")].contains(" disabled"))
            .collect()
    };

    let idle = render(table(), json!({}));
    assert!(idle.contains("aria-label=\"Select all on this page\""));
    let wrapper = tag_around(&idle, "class=\"kxed-table-row-actions\"");
    assert!(!wrapper.contains("inert"), "{wrapper}");
    assert_eq!(switches(&idle), [false, false]);

    let picked = render(table(), json!({"$table": {"users": {"selected": ["1"]}}}));
    let wrappers: Vec<&str> = picked
        .match_indices("class=\"kxed-table-row-actions\"")
        .map(|(at, _)| &picked[at..at + picked[at..].find('>').expect("tag end")])
        .collect();
    assert_eq!(wrappers.len(), 2);
    assert!(
        wrappers
            .iter()
            .all(|tag| tag.contains(" inert") && tag.contains("aria-disabled=\"true\"")),
        "{wrappers:?}"
    );
    assert_eq!(switches(&picked), [true, true]);
    assert!(picked.contains("1 selected on this page"), "{picked}");
    assert!(picked.contains("Select all 2 on this page"), "{picked}");
}

#[tokio::test]
async fn clearing_the_selection_through_the_event_empties_the_state() {
    let mut state = users(2).await;
    let target = state.selected_target();
    state
        .handle_event(&update(&target, json!({"$page": true})))
        .await;
    let intent = json!({"$table": {"users": {"selected": {"$page": true}}}});
    assert_eq!(state.selection(&intent), vec!["1", "2"]);

    state.handle_event(&update(&target, json!([]))).await;
    let cleared = json!({"$table": {"users": {"selected": []}}});
    assert!(state.selection(&cleared).is_empty());
    assert!(!render(table(&state), cleared).contains("kxed-action-bar"));
}

#[tokio::test]
async fn the_floating_position_chooses_the_side_of_the_viewport() {
    let state = users(2).await;
    let picked = json!({"$table": {"users": {"selected": ["1"]}}});
    let classes = |position| {
        let html = render(table(&state).action_bar_position(position), picked.clone());
        tag_around(&html, "class=\"kxed-action-bar").to_string()
    };
    assert!(classes(ActionBarPosition::Bottom).contains("kxed-action-bar-bottom\""));
    assert!(
        classes(ActionBarPosition::BottomStart)
            .contains("kxed-action-bar-bottom kxed-action-bar-start\"")
    );
    assert!(
        classes(ActionBarPosition::BottomEnd)
            .contains("kxed-action-bar-bottom kxed-action-bar-end\"")
    );
}

/// 关闭键与 Escape 走同一个键：它向选中路径写空数组，不显示关闭键时只留一个隐藏的。
#[tokio::test]
async fn the_close_button_clears_the_selection_and_backs_escape() {
    let state = users(2).await;
    let picked = json!({"$table": {"users": {"selected": ["1"]}}});
    let clears =
        "data-livecell-update=\"field:$table.users.selected\" data-livecell-update-value=\"[]\"";

    let shown = render(table(&state), picked.clone());
    let close = tag_around(&shown, "kxed-action-bar-close");
    assert!(
        close.contains("kxed-close-button") && close.contains(clears),
        "{close}"
    );
    assert!(close.contains("aria-label=\"Clear selection\""), "{close}");
    assert!(!shown.contains("data-kxed-close-on-escape"));

    let hidden = render(
        table(&state)
            .without_action_bar_close_button()
            .action_bar_close_on_escape(),
        picked.clone(),
    );
    assert!(tag_around(&hidden, "class=\"kxed-action-bar").contains("data-kxed-close-on-escape"));
    let close = tag_around(&hidden, "kxed-action-bar-close");
    assert!(
        close.contains(" hidden") && close.contains(clears),
        "{close}"
    );

    let none = render(table(&state).without_action_bar_close_button(), picked);
    assert!(!none.contains("kxed-action-bar-close"));
}

#[tokio::test]
async fn bulk_actions_disable_by_count_and_confirm_before_running() {
    let state = users(2).await;
    let floating = |store: Value| render(table(&state), store);

    let mut open = crate::sdui::actions::modal_testing::open_state(&["purge"]);
    open["$table"] = json!({"users": {"selected": ["1"]}});
    let one = floating(open);
    assert!(tag_around(&one, "data-livecell-click=\"merge\"").contains(" disabled"));
    assert!(one.contains("role=\"dialog\""));
    assert!(one.contains("kxed-color-danger"));
    let bottom = one.find("kxed-action-bar-bottom").expect("floating bar");
    assert!(bottom > one.find("kxed-table-scroll").expect("scroll region"));
    assert!(!one.contains("kxed-action-bar-top"));

    let two = floating(json!({"$table": {"users": {"selected": ["1", "2"]}}}));
    assert!(!tag_around(&two, "data-livecell-click=\"merge\"").contains(" disabled"));
}

#[tokio::test]
async fn bulk_actions_take_the_toolbar_defaults_and_danger_stays_red() {
    let state = users(2).await;
    let html = render(
        table(&state),
        json!({"$table": {"users": {"selected": ["1", "2"]}}}),
    );
    let actions = &html[html.find("kxed-action-bar-actions").expect("actions")..];
    let merge = tag_around(actions, "data-livecell-click=\"merge\"");
    assert!(merge.contains("kxed-button-default"), "{merge}");
    assert!(merge.contains("data-kxed-size=\"compact-sm\""), "{merge}");
    let purge = tag_around(actions, "kxed-color-danger");
    assert!(purge.contains("kxed-button-outline"), "{purge}");
}
