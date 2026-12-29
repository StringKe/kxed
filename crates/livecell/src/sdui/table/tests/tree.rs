use super::support::{Render, expanded_tags, update};
use crate::sdui::overlay::Popconfirm;
use crate::sdui::table::query::TableQuery;
use crate::sdui::table::records::{MemoryRecords, tree_records};
use crate::sdui::table::state::{TableEvent, TableState};
use crate::sdui::table::{RowCheckState, Table, TextColumn};
use crate::sdui::{Closure, SchemaComponentExt};
use serde_json::{Value, json};
use std::sync::Arc;

fn nodes() -> Vec<Value> {
    vec![
        json!({"id": 1, "name": "root 1", "parent_id": null}),
        json!({"id": 2, "name": "root 2", "parent_id": null}),
        json!({"id": 3, "name": "root 3"}),
        json!({"id": 11, "name": "child 11", "parent_id": 1}),
        json!({"id": 12, "name": "child 12", "parent_id": 1}),
        json!({"id": 111, "name": "leaf 111", "parent_id": 11}),
        json!({"id": 21, "name": "child 21", "parent_id": 2}),
    ]
}

async fn tree(per_page: u32, strict: bool) -> TableState {
    let mut state = TableState::new("files", Arc::new(MemoryRecords::new(nodes()))).with_defaults(
        TableQuery::new()
            .with_per_page(per_page)
            .with_tree("parent_id"),
    );
    if strict {
        state = state.check_strictly();
    }
    state.read_location("/files", None);
    state.load().await;
    state
}

fn keys(state: &TableState) -> Vec<String> {
    state
        .loaded_records()
        .into_iter()
        .map(|record| record.key().to_string())
        .collect()
}

fn html(state: &TableState, render: &Render) -> String {
    Table::make(state)
        .column(TextColumn::make("name"))
        .selectable()
        .render_schema_to_string(&render.ctx())
}

/// 一个根节点下挂 150 个子节点：展开后已取回 151 行，超过选中集合上限 100。
#[tokio::test]
async fn select_all_on_a_large_tree_stops_at_the_selection_limit() {
    let mut rows = vec![json!({"id": 1, "name": "root", "parent_id": null})];
    rows.extend((0..150).map(|n| json!({"id": 1000 + n, "name": "leaf", "parent_id": 1})));
    let mut state = TableState::new("files", Arc::new(MemoryRecords::new(rows)))
        .with_defaults(TableQuery::new().with_tree("parent_id"));
    state.read_location("/files", None);
    state.load().await;
    let expanded = state.expanded_target();
    state.handle_event(&update(&expanded, json!(["1"]))).await;
    assert_eq!(state.loaded_records().len(), 151);
    let target = state.selected_target();
    state
        .handle_event(&update(&target, json!({"$page": true})))
        .await;
    let intent = json!({"$table": {"files": {"selected": {"$page": true}}}});
    let selected = state.selection(&intent);
    assert_eq!(selected.len(), 100);

    let render = Render::new(json!({"$table": {"files": {"selected": selected}}}));
    let page = html(&state, &render);
    let bar = &page[page.find("class=\"kxed-action-bar").expect("bar")..];
    assert!(!bar.contains("{&quot;$page&quot;:true}"));
}

#[tokio::test]
async fn selection_and_header_follow_the_loaded_keys_for_every_subset() {
    for strict in [false, true] {
        let mut state = tree(10, strict).await;
        let expanded = state.expanded_target();
        state.handle_event(&update(&expanded, json!(["1"]))).await;
        let page = ["1", "11", "12", "2", "3"];
        assert_eq!(keys(&state), page);
        for mask in 0..1 << page.len() {
            let selected: Vec<_> = page
                .iter()
                .enumerate()
                .rev()
                .filter_map(|(i, &key)| (mask & (1 << i) != 0).then_some(key))
                .collect();
            let mut stored = vec!["111", "21", "unknown"];
            stored.extend(selected.repeat(2));
            let render = Render::new(json!({"$table": {"files": {"selected": stored}}}));
            assert_eq!(state.selected(&render.ctx()), selected);
            let expected = match selected.len() {
                0 => "false",
                n if n == page.len() => "true",
                _ => "mixed",
            };
            let markup = html(&state, &render);
            let header = markup
                .split('>')
                .find(|tag| tag.contains("kxed-table-select-all"))
                .unwrap();
            assert!(
                header.contains(&format!("aria-checked=\"{expected}\"")),
                "{header}"
            );
            assert_eq!(
                header.contains("data-livecell-update-value=\"[]\""),
                expected == "true"
            );
        }
    }
}

#[tokio::test]
async fn tree_pagination_counts_and_pages_root_rows_only() {
    let first = tree(2, false).await;
    assert_eq!(first.snapshot().total(), Some(3));
    assert_eq!(keys(&first), ["1", "2"]);
    assert!(
        first
            .records()
            .iter()
            .all(|record| record.awaits_children())
    );
    assert_eq!(first.total_pages(), Some(2));

    let mut second = tree(2, false).await;
    second.read_location("/files", Some("files_page=2"));
    second.load().await;
    assert_eq!(keys(&second), ["3"]);
    assert!(!second.records()[0].has_children());
}

#[tokio::test]
async fn expanding_a_node_loads_its_children_lazily_and_renders_them_indented() {
    let mut state = tree(10, false).await;
    let target = state.expanded_target();
    let outcome = state
        .handle_event(&update(&target, json!({"$toggle": "1"})))
        .await;
    assert_eq!(outcome, TableEvent::Unchanged);
    assert!(state.is_expanded("1"));
    assert_eq!(keys(&state), ["1", "11", "12", "2", "3"]);
    assert_eq!(state.snapshot().total(), Some(3), "子行不进入根行分页");

    let render = Render::empty();
    let page = html(&state, &render);
    assert!(page.contains("data-depth=\"1\" data-livecell-key=\"row:11\""));
    assert!(page.contains("aria-expanded=\"true\""));
    assert!(page.contains("padding-inline-start:calc(var(--kxed-table-cell-x) + 1 * 1.25rem)"));
    assert!(page.contains("child 12"));
    assert!(!page.contains("leaf 111"), "未展开的子节点不渲染");

    state
        .handle_event(&update(&target, json!({"$toggle": "1"})))
        .await;
    assert!(!state.is_expanded("1"));
    assert!(!html(&state, &render).contains("child 11"));
}

#[tokio::test]
async fn tree_rows_report_level_position_and_expanded_state_inside_a_named_treegrid() {
    let mut state = tree(2, false).await;
    let target = state.expanded_target();
    state
        .handle_event(&update(&target, json!({"$toggle": "1"})))
        .await;
    let page = html(&state, &Render::empty());

    assert!(page.contains("role=\"treegrid\""), "{page}");
    assert!(page.contains("aria-multiselectable=\"true\""), "{page}");
    assert!(page.contains("aria-label=\"Table\""), "{page}");
    for row in [
        "aria-level=\"1\" aria-posinset=\"1\" aria-setsize=\"3\" aria-expanded=\"true\" data-depth=\"0\" data-livecell-key=\"row:1\"",
        "aria-level=\"2\" aria-posinset=\"1\" aria-setsize=\"2\" aria-expanded=\"false\" data-depth=\"1\" data-livecell-key=\"row:11\"",
        "aria-level=\"2\" aria-posinset=\"2\" aria-setsize=\"2\" data-depth=\"1\" data-livecell-key=\"row:12\"",
    ] {
        assert!(page.contains(row), "{row}: {page}");
    }
}

/// 同一行里树节点展开按钮与确认气泡的触发键并存：前者常驻展开态，不是浮层触发器。
#[tokio::test]
async fn an_expanded_tree_toggle_in_a_fixed_cell_is_not_a_popup_trigger() {
    let mut state = tree(10, false).await;
    let target = state.expanded_target();
    state
        .handle_event(&update(&target, json!({"$toggle": "1"})))
        .await;
    let page = Table::make(&state)
        .column(TextColumn::make("name").fixed_start())
        .row_actions([Popconfirm::make("delete")
            .label("Delete")
            .key(Closure::new(|ctx| {
                ctx.get("id").map(Value::to_string).unwrap_or_default()
            }))])
        .render_schema_to_string(&Render::empty().ctx());
    let toggle = page
        .find("type=\"button\" aria-expanded=\"true\"")
        .expect("expanded toggle");
    let cell = page[..toggle].rfind("<td").expect("toggle cell");
    assert!(
        page[cell..toggle].contains("kxed-table-fixed-start"),
        "{page}"
    );
    let expanded = expanded_tags(&page);
    assert!(!expanded.is_empty(), "{page}");
    assert!(
        expanded.iter().all(|tag| !tag.contains("aria-haspopup")),
        "{expanded:?}"
    );
    let trigger = page
        .find("aria-haspopup=\"dialog\"")
        .expect("popconfirm trigger");
    let start = page[..trigger].rfind('<').expect("trigger tag");
    let end = trigger + page[trigger..].find('>').expect("trigger end");
    assert!(page[start..end].contains("x-bind:aria-expanded="), "{page}");
}

#[tokio::test]
async fn a_replayed_expanded_array_restores_nested_nodes_after_a_remount() {
    let mut state = tree(10, false).await;
    let target = state.expanded_target();
    state
        .handle_event(&update(&target, json!(["1", "11"])))
        .await;
    assert_eq!(keys(&state), ["1", "11", "111", "12", "2", "3"]);
    assert!(state.is_expanded("11"));
}

#[tokio::test]
async fn checking_a_parent_selects_loaded_descendants_and_unchecking_a_child_clears_ancestors() {
    let mut state = tree(10, false).await;
    let expanded = state.expanded_target();
    state
        .handle_event(&update(&expanded, json!(["1", "11"])))
        .await;
    let selected = state.selected_target();
    let render = Render::empty();

    state.apply_event(&update(&selected, json!({"$toggle": "1"})));
    assert_eq!(state.selected(&render.ctx()), ["1", "11", "111", "12"]);

    state.apply_event(&update(&selected, json!({"$toggle": "111"})));
    assert_eq!(state.selected(&render.ctx()), ["12"]);
    assert_eq!(
        state.check_state("1", &["12".to_string()]),
        RowCheckState::Mixed
    );
    assert_eq!(
        state.check_state("11", &["12".to_string()]),
        RowCheckState::Unchecked
    );

    state.apply_event(&update(&selected, json!({"$toggle": "111"})));
    assert_eq!(state.selected(&render.ctx()), ["1", "11", "111", "12"]);
    let page = html(&state, &Render::empty());
    assert!(!page.contains("data-livecell-indeterminate"), "{page}");
    assert!(page.contains("data-livecell-update-value=\"{&quot;$toggle&quot;:&quot;11&quot;}\""));

    state.apply_event(&update(&selected, json!({"$toggle": "111"})));
    let mixed = html(&state, &Render::empty());
    assert!(mixed.contains("aria-checked=\"mixed\""), "{mixed}");
    assert!(mixed.contains("data-livecell-indeterminate"), "{mixed}");
    crate::sdui::csp_subset::assert_csp_subset(&mixed);
}

#[tokio::test]
async fn check_strictly_toggles_each_node_on_its_own() {
    let mut state = tree(10, true).await;
    let expanded = state.expanded_target();
    state
        .handle_event(&update(&expanded, json!({"$toggle": "1"})))
        .await;
    let selected = state.selected_target();
    state.apply_event(&update(&selected, json!({"$toggle": "1"})));
    let render = Render::empty();
    assert_eq!(state.selected(&render.ctx()), ["1"]);
    assert_eq!(
        state.check_state("1", &["11".to_string()]),
        RowCheckState::Unchecked
    );
}

#[tokio::test]
async fn a_selected_parent_carries_its_children_when_they_load_later() {
    let mut state = tree(10, false).await;
    let selected = state.selected_target();
    state.apply_event(&update(&selected, json!({"$toggle": "2"})));
    let expanded = state.expanded_target();
    state
        .handle_event(&update(&expanded, json!({"$toggle": "2"})))
        .await;
    assert_eq!(state.selected(&Render::empty().ctx()), ["2", "21"]);
}

#[test]
fn tree_records_nests_flat_rows_by_parent_and_drops_cycles() {
    let mut rows = nodes();
    rows.push(json!({"id": 7, "name": "loop a", "parent_id": 8}));
    rows.push(json!({"id": 8, "name": "loop b", "parent_id": 7}));
    let roots = tree_records(rows, "id", "parent_id");
    let root_keys: Vec<&str> = roots.iter().map(|record| record.key()).collect();
    assert_eq!(root_keys, ["1", "2", "3"]);
    let children: Vec<&str> = roots[0]
        .children()
        .unwrap_or_default()
        .iter()
        .map(|record| record.key())
        .collect();
    assert_eq!(children, ["11", "12"]);
    assert_eq!(
        roots[0].children().unwrap_or_default()[0]
            .children()
            .unwrap_or_default()[0]
            .key(),
        "111"
    );
}
