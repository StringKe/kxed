use super::support::{Render, strip_kx_anchors, update};
use crate::sdui::table::query::TableQuery;
use crate::sdui::table::records::MemoryRecords;
use crate::sdui::table::state::{TableEvent, TableState};
use crate::sdui::table::{
    AdvancedSearch, CompositeFilter, CustomFilter, FILTER_RESET, FILTER_SUBMIT, FilterBar,
    FiltersLayout, Table, TextColumn, TextFilter,
};
use crate::sdui::{ComponentEvent, ComponentOperation, Schema, SchemaComponentExt, TextInput};
use serde_json::{Value, json};
use std::sync::Arc;

fn table(state: &TableState, layout: FiltersLayout) -> Table {
    Table::make(state)
        .column(TextColumn::make("name"))
        .filter(CustomFilter::bound("Name", ["name"], |filter| {
            Schema::new().component(TextInput::make(filter.field_name("name")).label("Name"))
        }))
        .filters_layout(layout)
}

async fn users(layout: FiltersLayout) -> TableState {
    let rows = vec![
        json!({"id": 1, "name": "Ada"}),
        json!({"id": 2, "name": "Brian"}),
    ];
    let state = TableState::new("users", Arc::new(MemoryRecords::new(rows)))
        .with_defaults(TableQuery::new());
    let capabilities = table(&state, layout).capabilities();
    let mut state = state.declare(capabilities);
    state.read_location("/users", None);
    state.load().await;
    state
}

fn html(state: &TableState, layout: FiltersLayout) -> String {
    table(state, layout).render_schema_to_string(&Render::empty().ctx())
}

fn call(param: &str) -> ComponentEvent {
    ComponentEvent {
        target: "$table.users.$filters".to_string(),
        payload: json!({"params": [param]}),
        operation: ComponentOperation::Call {
            params: vec![json!(param)],
            metadata: Value::Null,
        },
    }
}

#[tokio::test]
async fn a_bound_custom_filter_writes_drafts_in_query_and_light_layouts_only() {
    for layout in [FiltersLayout::Query, FiltersLayout::Light] {
        let state = users(layout).await;
        let html = html(&state, layout);
        assert!(
            html.contains("data-livecell-field=\"$table.users.draft_name\""),
            "{html}"
        );
        assert!(!html.contains("field:$table.users.f_name"), "{html}");
    }
    let state = users(FiltersLayout::Panel).await;
    let panel = html(&state, FiltersLayout::Panel);
    assert!(
        panel.contains("data-livecell-field=\"$table.users.f_name\""),
        "{panel}"
    );
    assert!(!panel.contains("draft_name"), "{panel}");
}

#[tokio::test]
async fn the_default_bar_applies_on_change_and_reset_overwrites_the_stored_values() {
    let mut state = users(FiltersLayout::default()).await;
    let bar = html(&state, FiltersLayout::default());
    assert!(
        bar.contains("data-livecell-field=\"$table.users.f_name\""),
        "{bar}"
    );
    assert!(bar.contains("data-livecell-on-change="), "{bar}");
    // 提交键只在窄屏抽屉里，主行没有。
    let (row, drawer) = bar.split_once("kxed-bar-filter-backdrop").unwrap();
    assert!(!row.contains("data-kxed-filter-submit"), "{bar}");
    assert!(drawer.contains("data-kxed-filter-submit"), "{bar}");

    let typed = update("field:$table.users.f_name", json!("Ada"));
    assert_eq!(state.handle_event(&typed).await, TableEvent::Reload);
    assert_eq!(state.records().len(), 1);

    assert_eq!(state.apply_event(&call(FILTER_RESET)), TableEvent::Reload);
    assert_eq!(
        state.take_writes(),
        [("$table.users.f_name".to_string(), Value::Null)]
    );
}

fn named(key: &'static str) -> CustomFilter {
    CustomFilter::bound(key, [key], move |filter| {
        Schema::new().component(TextInput::make(filter.field_name(key)).label(key))
    })
}

async fn bar_html(bar: impl Fn() -> FilterBar, query: Option<&str>) -> String {
    let build = |state: &TableState| {
        Table::make(state)
            .column(TextColumn::make("name"))
            .filter_bar(bar())
    };
    let state = TableState::new("users", Arc::new(MemoryRecords::new([])));
    let capabilities = build(&state).capabilities();
    let mut state = state.declare(capabilities);
    state.read_location("/users", query);
    state.load().await;
    strip_kx_anchors(&build(&state).render_schema_to_string(&Render::empty().ctx()))
}

#[tokio::test]
async fn basic_filters_get_a_draft_copy_in_a_narrow_only_drawer() {
    let html = bar_html(
        || FilterBar::new().basic(named("name")),
        Some("users_f_name=Ada"),
    )
    .await;

    assert!(html.contains("kxed-bar-filter-narrow-only"), "{html}");
    assert!(html.contains("(width &lt; 36rem)"), "{html}");
    let (row, drawer) = html.split_once("kxed-bar-filter-backdrop").unwrap();
    assert!(row.contains("$table.users.f_name"), "{html}");
    assert!(!row.contains("draft_name"), "{html}");
    assert!(drawer.contains("$table.users.draft_name"), "{html}");
    assert!(row.contains("kxed-bar-filter-narrow\">1</span>"), "{html}");
}

#[tokio::test]
async fn the_narrow_drawer_lists_basic_filters_before_advanced_ones() {
    let bar = || {
        FilterBar::new()
            .basic(named("name"))
            .advanced(named("note"))
    };
    let html = bar_html(bar, None).await;

    assert!(!html.contains("kxed-bar-filter-narrow-only"), "{html}");
    let basic = html.find("kxed-bar-filter-drawer-basic").unwrap();
    let advanced = html.find("$table.users.draft_note").unwrap();
    assert!(basic < advanced, "{html}");
}

#[tokio::test]
async fn basic_filters_share_the_advanced_search_panel() {
    let bar = || {
        let search = AdvancedSearch::new().section("More", |s| s.filter(TextFilter::make("email")));
        FilterBar::new()
            .basic(named("name"))
            .advanced_search(search)
    };
    let html = bar_html(bar, None).await;

    assert_eq!(html.matches("kxed-bar-filter-drawer-basic").count(), 1);
    assert!(!html.contains("kxed-bar-filter-narrow-only"), "{html}");
    let title = "aria-labelledby=\"kxed-advanced-filter-modal-users-title\"";
    assert!(html.contains(title), "{html}");
}

#[tokio::test]
async fn the_advanced_search_transition_classes_match_its_presentation() {
    for (drawer, classes) in [
        (
            false,
            [
                "kxed-filter-modal-enter",
                "kxed-filter-modal-enter-start",
                "kxed-filter-modal-leave",
                "kxed-filter-modal-leave-end",
            ],
        ),
        (
            true,
            [
                "kxed-bar-drawer-enter",
                "kxed-bar-drawer-enter-start",
                "kxed-bar-drawer-leave",
                "kxed-bar-drawer-leave-end",
            ],
        ),
    ] {
        let bar = || {
            let search = AdvancedSearch::new().filter(named("name"));
            let search = if drawer { search } else { search.modal() };
            FilterBar::new().advanced_search(search)
        };
        let html = bar_html(bar, None).await;

        let names = ["enter", "enter-start", "leave", "leave-end"];
        for (name, class) in names.into_iter().zip(classes) {
            let attr = format!("x-transition:{name}=\"{class}\"");
            // 遮罩与面板各一份。
            assert_eq!(html.matches(&attr).count(), 2, "{attr}: {html}");
        }
        // 面板写打开标记锁背景滚动；背景停用时运行时按 ref 留下遮罩。
        for attr in [
            "x-bind:data-kxed-open=\"kxedOpen()\"",
            "x-ref=\"kxedDrawerBackdrop\"",
        ] {
            assert_eq!(html.matches(attr).count(), 1, "{attr}: {html}");
        }
    }
}

#[tokio::test]
async fn a_key_shared_with_the_advanced_search_gets_one_draft_control() {
    for inline in [false, true] {
        let bar = || {
            let search = AdvancedSearch::new().filter(named("name"));
            let search = if inline { search.inline() } else { search };
            FilterBar::new()
                .basic(named("name"))
                .advanced_search(search)
        };
        let html = bar_html(bar, None).await;

        let drafts = html.matches("data-livecell-field=\"$table.users.draft_name\"");
        assert_eq!(drafts.count(), 1, "{html}");
        // 内联卡片下抽屉里没有别的可放，不渲染空抽屉；非内联时高级面板本身就是那个抽屉。
        assert_eq!(html.contains("kxed-bar-filter-backdrop"), !inline, "{html}");
    }
}

#[tokio::test]
async fn a_fixed_schema_custom_filter_stays_in_the_bar_and_renders_once() {
    let bar = || {
        let field = TextInput::make("$table.users.f_name").label("Name");
        FilterBar::new().basic(CustomFilter::make(
            "Name",
            ["name"],
            Schema::new().component(field),
        ))
    };
    let html = bar_html(bar, None).await;

    let fields = html.matches("data-livecell-field=\"$table.users.f_name\"");
    assert_eq!(fields.count(), 1, "{html}");
    assert!(html.contains("kxed-bar-filter-pinned"), "{html}");
    assert!(!html.contains("kxed-bar-filter-drawer"), "{html}");
}

#[tokio::test]
async fn the_two_copies_of_a_radio_composite_do_not_share_a_radio_group() {
    let bar = || {
        FilterBar::new().basic(
            CompositeFilter::make("dim")
                .radio()
                .option(TextFilter::make("name"))
                .option(TextFilter::make("email")),
        )
    };
    let html = bar_html(bar, None).await;

    let names: std::collections::BTreeSet<&str> = html
        .split("name=\"kxed-composite-")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect();
    assert_eq!(names.len(), 2, "{html}");
    let groups: Vec<&str> = html
        .split("class=\"kxed-filter-composite-radio-group\"")
        .skip(1)
        .filter_map(|rest| rest.split('>').next())
        .collect();
    assert_eq!(groups.len(), 2, "{html}");
    assert!(
        groups.iter().all(|tag| tag.contains("data-livecell-field")),
        "{html}"
    );
}

#[tokio::test]
async fn filling_one_composite_dimension_drops_the_other_one() {
    let build = |state: &TableState| {
        Table::make(state).column(TextColumn::make("name")).filter(
            CompositeFilter::make("dim")
                .option(TextFilter::make("name"))
                .option(TextFilter::make("email")),
        )
    };
    let init = TableState::new("users", Arc::new(MemoryRecords::new([])));
    let capabilities = build(&init).capabilities();
    let mut state = init.declare(capabilities);
    state.read_location("/users", Some("users_f_name=Ada"));

    state.apply_event(&update(
        "field:$table.users.f_email",
        json!("b@example.com"),
    ));
    assert_eq!(state.query().filter("name"), None);
    assert_eq!(state.query().filter("email"), Some(&json!("b@example.com")));
}

#[tokio::test]
async fn custom_filter_drafts_apply_on_submit_and_are_dropped_on_reset() {
    let mut state = users(FiltersLayout::Query).await;
    let draft = update("field:$table.users.draft_name", json!("Ada"));
    assert_eq!(state.apply_event(&draft), TableEvent::Unchanged);
    assert_eq!(state.query().filter("name"), None, "草稿不改查询");
    assert_eq!(state.filter_draft("name"), Some(&json!("Ada")));

    assert_eq!(
        state.handle_event(&call(FILTER_SUBMIT)).await,
        TableEvent::Reload
    );
    assert_eq!(state.query().filter("name"), Some(&json!("Ada")));
    assert!(!state.has_drafts());

    let draft = update("field:$table.users.draft_name", json!("Brian"));
    assert_eq!(state.apply_event(&draft), TableEvent::Unchanged);
    assert_eq!(state.apply_event(&call(FILTER_RESET)), TableEvent::Reload);
    assert_eq!(state.filter_draft("name"), None);
    assert_eq!(state.query().filter("name"), None);
    assert_eq!(state.url_for(state.query()), "/users");
}
