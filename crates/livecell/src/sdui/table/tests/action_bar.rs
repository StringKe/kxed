//! Table 的批量操作条：只在选中非空时出现，全选发整页意图，清除选择经 `handle_event` 后集合为空，批量动作按选中数禁用或先弹确认。

use super::support::{update, users, Render};
use crate::sdui::table::{Table, TextColumn};
use crate::sdui::{Action, ActionBarPosition, ClosureCtx, Color, SchemaComponentExt};
use serde_json::{json, Value};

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
    assert!(!html.contains("role=\"toolbar\""));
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
    assert!(tag_around(&html, "class=\"kxed-action-bar").contains("role=\"toolbar\""));
    assert!(tag_around(&html, "kxed-action-bar-count").contains("aria-live=\"polite\""));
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
    assert!(
        !merge.contains("data-kxed-size"),
        "默认 sm 档不写属性：{merge}"
    );
    let purge = tag_around(actions, "kxed-color-danger");
    assert!(purge.contains("kxed-button-outline"), "{purge}");
}
