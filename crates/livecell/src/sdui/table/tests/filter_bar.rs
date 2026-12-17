use super::support::{strip_kx_anchors, update, Render};
use crate::sdui::table::query::{FilterCondition, FilterMatch, FilterOp, TableQuery};
use crate::sdui::table::records::MemoryRecords;
use crate::sdui::table::state::{TableEvent, TableState, FILTER_ADD_CONDITION, FILTER_SUBMIT};
use crate::sdui::table::{
    BarFilter, CustomFilter, DateRangeFilter, FilterBar, FilterBuilder, FilterField, FilterOption,
    FilterState, FilterTier, FiltersLayout, NumberRangeFilter, QueryFilter, SelectFilter, Table,
    TableFilter, TernaryFilter, TextColumn, TextFilter,
};
use crate::sdui::{ComponentEvent, ComponentOperation, Schema, SchemaComponentExt, TextInput};
use serde_json::{json, Value};
use std::sync::Arc;

fn call_params(target: &str, params: Vec<Value>) -> ComponentEvent {
    ComponentEvent {
        target: target.to_string(),
        payload: json!({}),
        operation: ComponentOperation::Call {
            params,
            metadata: Value::Null,
        },
    }
}

fn sample_rows() -> Vec<Value> {
    vec![
        json!({"id": 1, "name": "Alice", "status": "open", "amount": 150}),
        json!({"id": 2, "name": "Bob", "status": "closed", "amount": 400}),
    ]
}

fn sample_builder() -> FilterBuilder {
    FilterBuilder::make()
        .field(FilterField::text("name").label("Name").allow_contains())
        .field(FilterField::number("amount").label("Amount").allow_null())
        .field(FilterField::select("status").label("Status").options([
            FilterOption::new("open", "Open"),
            FilterOption::new("closed", "Closed"),
        ]))
        .field(FilterField::date("created_at").label("Created"))
        .field(FilterField::boolean("vip").label("VIP").labels("Yes", "No"))
        .allow_or()
        .with_max_conditions(5)
}

#[test]
fn builtin_filters_expose_keys_tiers_and_summaries() {
    let exact = TextFilter::make("email").label("Email").trim();
    assert_eq!(exact.wire_key(), "email");
    assert_eq!(TableFilter::tier(&exact), FilterTier::Basic);

    let prefix = TextFilter::make("code").prefix().advanced();
    assert_eq!(prefix.wire_key(), "code_prefix");
    assert!(prefix.is_advanced());

    let contains = TextFilter::make("note").contains();
    assert_eq!(contains.wire_key(), "note_contains");

    let range = NumberRangeFilter::make("price")
        .label("Price")
        .integer()
        .prefix("$")
        .advanced();
    assert_eq!(range.keys(), vec!["price_min", "price_max"]);
    assert!(range.is_advanced());

    assert!(SelectFilter::make("role").advanced().is_advanced());
    assert!(TernaryFilter::make("active").advanced().is_advanced());
    assert!(DateRangeFilter::make("created").advanced().is_advanced());
    assert!(CustomFilter::make(
        "custom",
        ["x"],
        Schema::new().component(TextInput::make("x"))
    )
    .advanced()
    .is_advanced());

    let mut state = TableState::new("items", Arc::new(MemoryRecords::new([]))).declare(
        crate::sdui::table::TableCapabilities::new().filters(["email", "price_min", "price_max"]),
    );
    state.read_location(
        "/items",
        Some("items_f_email=%20alice%20&items_f_price_min=100"),
    );
    let render = Render::empty();
    let p_email = crate::sdui::table::PreparedFilter::new(&state, render.ctx(), exact.keys());
    assert_eq!(exact.summary(&p_email).as_deref(), Some("alice"));
    assert_eq!(exact.indicator(&p_email).as_deref(), Some("Email: alice"));

    let p_price = crate::sdui::table::PreparedFilter::new(&state, render.ctx(), range.keys());
    assert_eq!(range.summary(&p_price).as_deref(), Some(">= 100"));

    state.read_location("/items", Some("items_f_price_max=500"));
    let p_price_max = crate::sdui::table::PreparedFilter::new(&state, render.ctx(), range.keys());
    assert_eq!(range.summary(&p_price_max).as_deref(), Some("<= 500"));

    state.read_location(
        "/items",
        Some("items_f_price_min=100&items_f_price_max=500"),
    );
    let p_price_both = crate::sdui::table::PreparedFilter::new(&state, render.ctx(), range.keys());
    assert_eq!(range.summary(&p_price_both).as_deref(), Some("100 ~ 500"));
}

#[test]
fn select_filter_searchable_uses_combobox_search_and_filter_field_defaults() {
    let text_field = FilterField::text("title");
    assert_eq!(
        text_field.allowed_operators(),
        &[FilterOp::Eq, FilterOp::Ne, FilterOp::Prefix]
    );
    let with_contains = FilterField::text("title").allow_contains().allow_null();
    assert!(with_contains
        .allowed_operators()
        .contains(&FilterOp::Contains));
    assert!(with_contains
        .allowed_operators()
        .contains(&FilterOp::IsNull));
    assert!(with_contains
        .allowed_operators()
        .contains(&FilterOp::IsNotNull));

    let cap = sample_builder().capabilities();
    assert!(cap.allows_filter_or());
    assert_eq!(cap.max_filter_conditions(), 5);
    assert!(cap.allows_advanced_filter("name", FilterOp::Contains));
    assert!(cap.allows_advanced_filter("amount", FilterOp::Between));

    let no_or_cap = FilterBuilder::new()
        .field(FilterField::text("name"))
        .allow_or()
        .without_or()
        .capabilities();
    assert!(!no_or_cap.allows_filter_or());

    let state = FilterState::new("items");
    let searchable = SelectFilter::make("tag")
        .label("Tag")
        .searchable()
        .multiple()
        .options([FilterOption::new("vip", "VIP")]);
    let html = QueryFilter::make(&state)
        .filter(searchable)
        .render_to_string();
    assert!(html.contains("kxedPicker({search:"), "{html}");
    assert!(html.contains("kxed-options-search"), "{html}");
    assert!(html.contains("aria-multiselectable=\"true\""), "{html}");
}

#[tokio::test]
async fn bar_layout_renders_basic_bar_drawer_builder_and_active_chips() {
    let bar = FilterBar::new()
        .basic(
            TextFilter::make("name")
                .label("Name")
                .placeholder("Search name"),
        )
        .advanced(NumberRangeFilter::make("amount").label("Amount"))
        .builder(sample_builder())
        .with_columns(3);

    let make_table = |state: &TableState| {
        let bar = FilterBar::new()
            .basic(
                TextFilter::make("name")
                    .label("Name")
                    .placeholder("Search name"),
            )
            .advanced(NumberRangeFilter::make("amount").label("Amount"))
            .builder(sample_builder())
            .with_columns(3);
        Table::make(state)
            .column(TextColumn::make("name"))
            .filter_bar(bar)
    };

    let init = TableState::new("orders", Arc::new(MemoryRecords::new(sample_rows())));
    let capabilities = make_table(&init).capabilities();
    assert!(capabilities.allows_filter("name"));
    assert!(capabilities.allows_filter("amount_min"));
    assert!(capabilities.allows_advanced_filter("amount", FilterOp::Between));
    assert_eq!(bar.capabilities().columns(["name"]), capabilities);

    let mut state = init.declare(capabilities);
    let conds = serde_json::to_string(&vec![
        FilterCondition::between("amount", 100, 500),
        FilterCondition::eq("vip", true),
    ])
    .unwrap();
    let query = format!("orders_f_name=Alice&orders_fm=any&orders_fc={conds}");
    state.read_location("/orders", Some(&query));
    state.load().await;

    let ctx = Render::empty();
    let html = strip_kx_anchors(&make_table(&state).render_schema_to_string(&ctx.ctx()));

    assert!(html.contains("class=\"kxed-bar-filter-scope\""), "{html}");
    assert!(html.contains("class=\"kxed-bar-filter\""), "{html}");
    assert!(html.contains("data-kxed-filter-form=\"\""), "{html}");
    assert!(html.contains("data-kxed-filter-submit=\"\""), "{html}");
    assert!(html.contains("class=\"kxed-bar-filter-fields\""), "{html}");
    assert!(html.contains("class=\"kxed-bar-filter-actions\""), "{html}");
    assert!(html.contains("kxed-bar-filter-advanced-trigger"), "{html}");
    assert!(
        html.contains("<span class=\"kxed-query-filter-count\">2</span>"),
        "{html}"
    );
    assert!(
        html.contains("class=\"kxed-bar-filter-backdrop\""),
        "{html}"
    );
    assert!(html.contains("class=\"kxed-bar-filter-drawer\""), "{html}");
    assert!(html.contains("kxed-bar-drawer-enter"), "{html}");
    assert!(
        html.contains("class=\"kxed-bar-filter-drawer-head\""),
        "{html}"
    );
    assert!(
        html.contains("class=\"kxed-bar-filter-drawer-body\""),
        "{html}"
    );
    assert!(
        html.contains("class=\"kxed-bar-filter-drawer-footer\""),
        "{html}"
    );
    assert!(
        html.contains("class=\"kxed-filter-number-range\""),
        "{html}"
    );
    assert!(html.contains("class=\"kxed-filter-builder\""), "{html}");
    assert!(
        html.contains("class=\"kxed-filter-builder-match\""),
        "{html}"
    );
    assert!(
        html.contains("class=\"kxed-filter-builder-range\""),
        "{html}"
    );
    assert!(html.contains("class=\"kxed-filter-chips\""), "{html}");
    assert!(
        html.contains("class=\"kxed-filter-chip-label\">Name</span>"),
        "{html}"
    );
    assert!(
        html.contains("class=\"kxed-filter-chip-value\">Alice</span>"),
        "{html}"
    );
    assert!(
        html.contains("class=\"kxed-filter-chip-label\">Amount</span>"),
        "{html}"
    );
    assert!(
        html.contains("class=\"kxed-filter-chip-label\">VIP</span>"),
        "{html}"
    );
    assert!(html.contains("class=\"kxed-filter-chips-clear\""), "{html}");

    // 关闭 active_chips 后不再渲染胶囊条。
    let no_chips_html = strip_kx_anchors(
        &make_table(&state)
            .with_active_chips(false)
            .render_schema_to_string(&ctx.ctx()),
    );
    assert!(
        !no_chips_html.contains("class=\"kxed-filter-chips\""),
        "{no_chips_html}"
    );
}

/// Light 布局同样给 `advanced_filter_modal` 渲染弹窗入口，规则构造器不会因为换了布局而用不到。
#[tokio::test]
async fn light_layout_renders_the_advanced_modal_trigger() {
    let make = |state: &TableState| {
        Table::make(state)
            .column(TextColumn::make("name"))
            .filter(TextFilter::make("name").label("Name"))
            .advanced_filter_modal(sample_builder())
            .filters_layout(FiltersLayout::Light)
    };
    let init = TableState::new("orders", Arc::new(MemoryRecords::new(sample_rows())));
    let cap = make(&init).capabilities();
    let mut state = init.declare(cap);
    state.read_location("/orders", None);
    state.load().await;
    let ctx = Render::empty();
    let html = strip_kx_anchors(&make(&state).render_schema_to_string(&ctx.ctx()));
    assert!(html.contains("class=\"kxed-light-filter\""), "{html}");
    assert!(
        html.contains("kxed-query-filter-advanced-trigger"),
        "{html}"
    );
    assert!(html.contains("class=\"kxed-filter-modal\""), "{html}");
}

#[tokio::test]
async fn query_layout_hides_mode_switch_and_supports_advanced_modal_and_standalone_bar_filter() {
    let make_plain_query = |state: &TableState| {
        Table::make(state)
            .column(TextColumn::make("name"))
            .filter(TextFilter::make("name").label("Name"))
            .advanced_filter(NumberRangeFilter::make("amount").label("Amount"))
            .filter_builder(sample_builder())
            .filters_layout(FiltersLayout::Query)
    };
    let make_modal_query = |state: &TableState| {
        Table::make(state)
            .column(TextColumn::make("name"))
            .filter(TextFilter::make("name").label("Name"))
            .advanced_filter(NumberRangeFilter::make("amount").label("Amount"))
            .advanced_filter_modal(sample_builder())
            .filters_layout(FiltersLayout::Query)
    };
    let init = TableState::new("orders", Arc::new(MemoryRecords::new(sample_rows())));
    let cap = make_plain_query(&init).capabilities();
    let mut state = init.declare(cap);
    state.read_location("/orders", Some("orders_f_amount_min=50"));
    state.load().await;

    let ctx = Render::empty();
    let simple_html =
        strip_kx_anchors(&make_plain_query(&state).render_schema_to_string(&ctx.ctx()));
    assert!(
        !simple_html.contains("kxed-filter-mode-switch"),
        "QueryLayout 常规页去掉顶部普通/高级切换条：{simple_html}"
    );
    assert!(
        simple_html.contains("<span class=\"kxed-query-filter-hidden-count\">1</span>"),
        "{simple_html}"
    );
    assert!(
        simple_html.contains("class=\"kxed-filter-builder\""),
        "挂了 filter_builder 就渲染高级构造器入口：{simple_html}"
    );

    // 显式开启 advanced_modal 后，渲染次级弹窗入口与居中弹窗内的条件构造器。
    assert_eq!(
        state.apply_event(&call_params(
            &state.filters_action(),
            vec![json!(FILTER_ADD_CONDITION), json!("status")]
        )),
        TableEvent::Unchanged
    );
    let adv_html = strip_kx_anchors(&make_modal_query(&state).render_schema_to_string(&ctx.ctx()));
    assert!(
        adv_html.contains("kxed-query-filter-advanced-trigger"),
        "{adv_html}"
    );
    assert!(
        adv_html.contains("class=\"kxed-filter-modal\""),
        "{adv_html}"
    );
    assert!(
        adv_html.contains("x-on:keydown.escape.window=\"kxedEscape($event)\""),
        "{adv_html}"
    );
    assert!(
        adv_html.contains("x-on:keydown.tab.window=\"kxedTrap($event)\""),
        "{adv_html}"
    );
    assert!(adv_html.contains("kxed-filter-builder-add"), "{adv_html}");
    assert!(
        adv_html.contains("class=\"kxed-filter-builder\""),
        "{adv_html}"
    );
    assert!(
        adv_html.contains("class=\"kxed-filter-builder-row\""),
        "{adv_html}"
    );
    assert!(
        adv_html.contains("class=\"kxed-close-button kxed-filter-builder-remove\""),
        "{adv_html}"
    );

    // 独立 BarFilter 组件复用同一套渲染与提交语义。
    let f_state = FilterState::new("feed");
    let build_bar = |s: &FilterState| {
        BarFilter::make(s)
            .basic(TextFilter::make("q").label("Keyword"))
            .builder(FilterBuilder::make().field(FilterField::text("q").label("Keyword")))
    };
    let cap = build_bar(&f_state).capabilities();
    let mut f_state = f_state.declare(cap);
    f_state.read_location("/feed", None);
    assert_eq!(
        f_state.apply_event(&update("field:$table.feed.draft_q", json!("rust"))),
        TableEvent::Unchanged
    );
    assert_eq!(
        f_state.apply_event(&call_params(
            "$table.feed.$filters",
            vec![json!(FILTER_SUBMIT)]
        )),
        TableEvent::Reload
    );
    assert_eq!(f_state.url(), "/feed?feed_f_q=rust");
    let standalone_html = strip_kx_anchors(&build_bar(&f_state).render_to_string());
    assert!(
        standalone_html.contains("class=\"kxed-bar-filter\"")
            && standalone_html.contains("class=\"kxed-filter-chips\""),
        "{standalone_html}"
    );
    let _ = TableQuery::new().with_filter_match(FilterMatch::All);
}

#[tokio::test]
async fn a_filter_bar_without_a_layout_follows_the_host_default_and_an_explicit_one_wins() {
    let mut state = TableState::new("orders", Arc::new(MemoryRecords::new(sample_rows())));
    state.load().await;
    let render = |bar: FilterBar| {
        let table = Table::make(&state)
            .column(TextColumn::make("name"))
            .filter_bar(bar.basic(TextFilter::make("name").label("Name")))
            .filters_layout_or(FiltersLayout::Light);
        strip_kx_anchors(&table.render_schema_to_string(&Render::empty().ctx()))
    };
    let unset = render(FilterBar::new());
    assert!(unset.contains("kxed-light-filter-label"), "{unset}");
    assert!(!unset.contains("class=\"kxed-bar-filter\""), "{unset}");
    let explicit = render(FilterBar::new().bar());
    assert!(explicit.contains("class=\"kxed-bar-filter\""), "{explicit}");
    assert!(!explicit.contains("kxed-light-filter-label"), "{explicit}");
}
