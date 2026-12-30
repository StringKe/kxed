use super::support::{Render, expanded_tags, rows, update};
use crate::sdui::table::query::{TableDensity, TableQuery};
use crate::sdui::table::records::{
    MemoryRecords, RecordError, RecordPage, RecordSource, record_loader,
};
use crate::sdui::table::state::{TableEvent, TableState};
use crate::sdui::table::{Table, TextColumn};
use crate::sdui::{Button, Link, SchemaComponentExt, Size};
use serde_json::{Value, json};
use std::sync::Arc;

fn columns(state: &TableState) -> Table {
    Table::make(state)
        .column(TextColumn::make("id"))
        .column(TextColumn::make("name"))
        .column(TextColumn::make("status"))
        .reorderable_columns()
        .with_density_select()
}

async fn located(query: Option<&str>) -> TableState {
    let state = TableState::new("users", Arc::new(MemoryRecords::new(rows())))
        .with_defaults(TableQuery::new().with_per_page(2));
    let capabilities = columns(&state).capabilities();
    let mut state = state.declare(capabilities);
    state.read_location("/users", query);
    state.load().await;
    state
}

fn html(table: Table) -> String {
    super::support::strip_kx_anchors(&table.render_schema_to_string(&Render::empty().ctx()))
}

/// 表头里直接写文字的单元格，按渲染顺序；前导列的表头只有控件，不计入。
fn header_order(html: &str) -> Vec<String> {
    let head = html.split("</thead>").next().unwrap_or_default();
    head.split("</th>")
        .filter_map(|cell| cell.rsplit('>').next())
        .filter(|text| !text.is_empty() && !text.contains('<'))
        .map(str::to_string)
        .collect()
}

#[tokio::test]
async fn every_density_renders_and_round_trips_through_the_url() {
    for density in TableDensity::ALL {
        let query = format!("users_density={}", density.as_str());
        let state = located(Some(&query)).await;
        assert_eq!(state.query().density(), Some(density));
        let page = html(columns(&state));
        assert!(!page.contains("<select"), "{page}");
        assert!(page.contains(&format!("data-density=\"{}\"", density.as_str())));
        assert!(page.contains("aria-selected=\"true\" data-kxed-label="));
        assert!(page.contains(&format!("data-kxed-value=\"{}\"", density.as_str())));
        assert!(page.contains(&format!("value=\"{}\"", density.as_str())));
        assert!(page.contains("data-kxed-density-select=\"users_density\""));
        assert!(!page.contains("data-livecell-model=\"field:$table.users.density\""));
    }

    let mut state = located(None).await;
    assert!(
        html(Table::make(&state).column(TextColumn::make("id")))
            .contains("data-density=\"middle\"")
    );
    let small = html(
        Table::make(&state)
            .column(TextColumn::make("id"))
            .density(TableDensity::Small),
    );
    assert!(small.contains("data-density=\"small\""));

    let outcome = state.apply_event(&update(&state.density_target(), json!("middle")));
    assert_eq!(outcome, TableEvent::Unchanged);
    assert!(!state.matches_location());
    assert_eq!(state.url_for(state.query()), "/users?users_density=middle");
    assert_eq!(TableDensity::parse("default"), None);
    assert_eq!(TableDensity::default(), TableDensity::Middle);
}

#[tokio::test]
async fn toolbar_size_reaches_the_bar_and_the_field_wrapped_selects_without_touching_density() {
    let state = located(None).await;
    let page = html(columns(&state).searchable().toolbar_size(Size::Xs));
    assert!(
        page.contains("<div class=\"kxed-table-toolbar\" data-kxed-size=\"xs\">"),
        "{page}"
    );
    assert!(
        page.contains("<div class=\"kxed-field\" data-kxed-size=\"xs\">"),
        "{page}"
    );
    assert!(page.contains("data-density=\"middle\""));
    let plain = html(columns(&state).searchable());
    assert!(
        plain.contains("<div class=\"kxed-table-toolbar\">"),
        "{plain}"
    );
    assert!(plain.contains("<div class=\"kxed-field\">"), "{plain}");

    let sized = html(
        columns(&state)
            .searchable()
            .group("status", "Status")
            .filters_layout(crate::sdui::table::FiltersLayout::Panel)
            .filter(crate::sdui::table::TextFilter::make("name").label("Name"))
            .toolbar_size(Size::Xs),
    );
    assert!(
        sized.contains("kxed-table-columns-trigger\" data-kxed-size=\"xs\""),
        "列设置 summary 随 toolbar_size 取档: {sized}"
    );
    assert!(
        sized.contains("kxed-table-filter-panel\"><summary class=\"kxed-button kxed-color-primary kxed-button-default\" data-kxed-size=\"xs\">"),
        "筛选面板 summary 随 toolbar_size 取档: {sized}"
    );
    assert_eq!(
        sized
            .matches(
                "kxed-select-panel kxed-picker-root kxed-select-compact\" data-kxed-size=\"xs\""
            )
            .count(),
        2,
        "密度与分组下拉随 toolbar_size 取档: {sized}"
    );
}

#[tokio::test]
async fn column_settings_move_columns_and_persist_the_order_in_the_url() {
    let mut state = located(None).await;
    assert_eq!(
        header_order(&html(columns(&state))),
        ["Id", "Name", "Status"]
    );

    let target = state.order_target();
    let outcome = state.apply_event(&update(&target, json!({"$move": "status", "by": -1})));
    assert_eq!(outcome, TableEvent::Unchanged);
    state.apply_event(&update(&target, json!({"$move": "status", "by": -1})));
    assert_eq!(
        header_order(&html(columns(&state))),
        ["Status", "Id", "Name"]
    );
    assert!(!state.matches_location());
    let url = state.url_for(state.query());
    assert_eq!(url, "/users?users_order=status%2Cid%2Cname");

    let (path, query) = url.split_once('?').unwrap_or_default();
    let mut reopened = located(None).await;
    reopened.read_location(path, Some(query));
    assert!(reopened.matches_location());
    assert_eq!(
        header_order(&html(columns(&reopened))),
        ["Status", "Id", "Name"]
    );

    let mut hidden = located(Some("users_order=name%2Csecret%2Cid")).await;
    assert_eq!(
        hidden.query().column_order(),
        Some(&["name".to_string(), "id".to_string()][..])
    );
    hidden.apply_event(&update(&hidden.columns_target(), json!(["id"])));
    assert_eq!(
        hidden.url_for(hidden.query()),
        "/users?users_cols=id&users_order=name%2Cid"
    );
    let page = html(columns(&hidden));
    assert_eq!(header_order(&page), ["Id"]);
    assert!(page.contains("{&quot;$move&quot;:&quot;id&quot;,&quot;by&quot;:-1}"));
}

#[tokio::test]
async fn fixed_columns_stick_with_accumulated_offsets_inside_a_scrolling_region() {
    let state = located(None).await;
    let page = html(
        Table::make(&state)
            .column(TextColumn::make("status"))
            .column(TextColumn::make("name").width("8rem").fixed_start())
            .column(TextColumn::make("id").width("4rem").fixed_start())
            .column(TextColumn::make("team.name").fixed_end())
            .selectable()
            .max_height("20rem")
            .scroll_x("60rem"),
    );
    assert_eq!(header_order(&page), ["Name", "Id", "Status", "Team name"]);
    assert!(page.contains("data-overflow=\"auto\""));
    assert!(page.contains("style=\"max-height:20rem\""));
    assert!(page.contains("data-max-height"));
    assert!(page.contains("data-sticky-head"));
    assert!(
        page.contains("style=\"min-width:60rem;--kxed-col-name:initial;--kxed-col-id:initial\"")
    );
    assert!(page.contains("x-bind:data-shadow-start=\"start\""));
    assert!(
        page.contains(
            "inset-inline-start:var(--kxed-pin-offset, calc(var(--kxed-table-lead) * 1))"
        )
    );
    assert!(page.contains(
        "inset-inline-start:var(--kxed-pin-offset, calc(var(--kxed-table-lead) * 1 + 8rem))"
    ));
    assert!(page.contains("inset-inline-end:var(--kxed-pin-offset, calc(0px))"));
    assert!(page.contains("kxed-table-fixed-start kxed-table-fixed-start-edge"));
    assert!(page.contains("kxed-table-lead kxed-table-fixed-start"));
}

#[tokio::test]
async fn sticky_header_marks_the_table_and_carries_a_validated_offset() {
    let state = located(None).await;
    let page = html(
        Table::make(&state)
            .column(TextColumn::make("name"))
            .sticky_header()
            .sticky_header_offset("3.5rem"),
    );
    assert!(page.contains("data-sticky-page"), "{page}");
    assert!(page.contains("--kxed-table-sticky-top:3.5rem"), "{page}");
    assert!(!page.contains("data-sticky-head"), "{page}");

    let plain = html(Table::make(&state).column(TextColumn::make("name")));
    assert!(!plain.contains("data-sticky-page"), "{plain}");
    let unsafe_offset = html(
        Table::make(&state)
            .column(TextColumn::make("name"))
            .sticky_header()
            .sticky_header_offset("1rem;color:red"),
    );
    assert!(
        !unsafe_offset.contains("--kxed-table-sticky-top"),
        "{unsafe_offset}"
    );
}

/// 行动作列按内容定宽时末端固定列读 runtime 实测的 `--kxed-table-actions-width`；关键字宽度从不进 `calc()`。
#[tokio::test]
async fn end_fixed_columns_sit_beside_a_content_sized_actions_column() {
    let state = located(None).await;
    let table = |actions: &str| {
        html(
            Table::make(&state)
                .column(TextColumn::make("name").width("auto").fixed_start())
                .column(TextColumn::make("id").fixed_start())
                .column(TextColumn::make("status"))
                .column(TextColumn::make("team.name").width("6rem").fixed_end())
                .row_actions([Button::make("Edit").action("edit")])
                .fixed_actions(actions),
        )
    };
    let start = "inset-inline-start:var(--kxed-pin-offset, calc(var(--kxed-table-lead) * 0))";
    let measured_end =
        "inset-inline-end:var(--kxed-pin-offset, calc(0px + var(--kxed-table-actions-width, 0px)))";
    for keyword in ["auto", "max-content", "min-content", "fit-content"] {
        let measured = table(keyword);
        assert!(measured.contains("data-kxed-actions-width"), "{measured}");
        assert!(!measured.contains("data-width"), "{measured}");
        let actions = measured
            .split('<')
            .filter_map(|s| s.split_once('>'))
            .find(|(tag, _)| tag.contains("data-kxed-table-actions"))
            .expect("actions header")
            .0;
        assert!(!actions.contains("width:"), "{keyword}: {actions}");
        assert!(!measured.contains(&format!("+ {keyword}")), "{measured}");
        assert!(!measured.contains("+ auto"), "{measured}");
        assert!(measured.contains(measured_end), "{measured}");
        assert!(measured.contains("x-bind:style=\"actions\""), "{measured}");
        assert!(measured.contains(start), "{measured}");
    }
    for length in ["7rem", "72px", "3.5em", "12%"] {
        let declared = table(length);
        assert!(!declared.contains("data-kxed-actions-width"), "{declared}");
        assert!(declared.contains("data-width"), "{declared}");
        let offset = format!("inset-inline-end:var(--kxed-pin-offset, calc(0px + {length}))");
        assert!(declared.contains(&offset), "{declared}");
        assert!(declared.contains(&format!("width:{length}")), "{declared}");
        assert!(
            !declared.contains("--kxed-table-actions-width"),
            "{declared}"
        );
        assert!(!declared.contains("x-bind:style"), "{declared}");
    }
}

#[tokio::test]
async fn a_forbidden_load_renders_its_own_state_instead_of_the_empty_state() {
    let source = record_loader(|_| async {
        Err::<RecordPage, _>(RecordError::forbidden("Ask an owner for access"))
    });
    let mut state = TableState::new("users", source);
    state.load().await;
    let page = html(
        Table::make(&state)
            .column(TextColumn::make("name"))
            .empty_message("No users yet")
            .empty_actions([Link::make("New user", "/users/create")])
            .forbidden_heading("Restricted")
            .forbidden_actions([Link::make("Back to teams", "/teams").button()]),
    );
    assert!(page.contains("data-state=\"forbidden\""));
    assert!(page.contains(">Restricted</p>"));
    assert!(page.contains("Ask an owner for access"));
    let actions = &page[page
        .find("kxed-table-state-actions")
        .expect("forbidden actions")..];
    assert!(actions.contains("href=\"/teams\""), "{page}");
    assert!(!page.contains("/users/create"), "{page}");
    assert!(!page.contains("No users yet"));
    assert!(!page.contains("data-state=\"empty\""));
    assert!(!page.contains("data-state=\"error\""));

    let mut empty = TableState::new("users", Arc::new(MemoryRecords::new(Vec::new())));
    empty.load().await;
    let page = html(Table::make(&empty).column(TextColumn::make("name")));
    assert!(page.contains("data-state=\"empty\""));
    assert!(!page.contains("data-state=\"forbidden\""));
}

#[tokio::test]
async fn an_unloaded_table_renders_a_skeleton_instead_of_an_empty_state() {
    let state = TableState::new("users", Arc::new(MemoryRecords::new(rows())));
    let page = html(
        Table::make(&state)
            .column(TextColumn::make("name"))
            .skeleton_rows(3)
            .loading_label("Loading users"),
    );
    assert_eq!(page.matches("data-state=\"loading\"").count(), 3);
    assert!(page.contains("role=\"status\">Loading users</span>"));
    assert!(!page.contains("data-state=\"empty\""));
}

/// 展开行的数据源：每行的展开数据在 event 里取回，渲染闭包只读结果。
struct Orders(MemoryRecords);

impl RecordSource for Orders {
    async fn load(&self, query: &TableQuery) -> Result<RecordPage, RecordError> {
        self.0.load(query).await
    }

    async fn detail(&self, _query: &TableQuery, key: &str) -> Result<Value, RecordError> {
        Ok(json!({"orders": [format!("order of {key}")]}))
    }
}

#[tokio::test]
async fn expandable_rows_prefetch_their_detail_and_expand_all_round_trips() {
    let mut state = TableState::new("users", Arc::new(Orders(MemoryRecords::new(rows()))))
        .with_defaults(TableQuery::new().with_per_page(2));
    state.read_location("/users", None);
    state.load().await;
    let table = |state: &TableState| {
        html(
            Table::make(state)
                .column(TextColumn::make("name").fixed_start())
                .expandable(|row, sink| {
                    let text = row.detail["orders"][0]
                        .as_str()
                        .unwrap_or("none")
                        .to_string();
                    sink.buf
                        .push_escaped(&format!("{} / {text}", row.record.key()));
                }),
        )
    };
    let closed = table(&state);
    assert!(closed.contains("aria-expanded=\"false\""));
    assert!(!closed.contains("kxed-table-expanded-row"));

    let target = state.details_target();
    state
        .handle_event(&update(&target, json!({"$toggle": "2"})))
        .await;
    assert_eq!(state.detail("2"), Some(&json!({"orders": ["order of 2"]})));
    let open = table(&state);
    assert!(open.contains("data-livecell-key=\"detail:2\""));
    assert!(open.contains(">2 / order of 2</td>"));
    assert!(!open.contains("order of 1"));
    // 展开按钮落在固定的前导格里，常驻展开态但不是浮层触发器。
    let toggle = open.find("aria-expanded=\"true\"").expect("open toggle");
    let cell = open[..toggle].rfind("<td").expect("lead cell");
    assert!(
        open[cell..toggle].contains("kxed-table-fixed-start"),
        "{open}"
    );
    assert!(
        open[cell..toggle].contains("kxed-table-expand-cell"),
        "{open}"
    );
    let expanded = expanded_tags(&open);
    assert!(!expanded.is_empty(), "{open}");
    assert!(
        expanded.iter().all(|tag| !tag.contains("aria-haspopup")),
        "{expanded:?}"
    );

    state
        .handle_event(&update(&target, json!({"$all": true})))
        .await;
    assert!(state.is_detail_open("1") && state.is_detail_open("2"));
    let all = table(&state);
    assert!(all.contains(">1 / order of 1</td>"));
    assert!(all.contains("aria-pressed=\"true\""));

    state.handle_event(&update(&target, json!([]))).await;
    assert!(!table(&state).contains("kxed-table-expanded-row"));
    let replayed: Value = json!(["1"]);
    state.handle_event(&update(&target, replayed)).await;
    assert!(table(&state).contains(">1 / order of 1</td>"));
}
