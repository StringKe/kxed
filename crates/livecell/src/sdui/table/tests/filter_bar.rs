use super::support::{Render, bar_row, strip_kx_anchors, update};
use crate::sdui::table::records::MemoryRecords;
use crate::sdui::table::state::{FILTER_SUBMIT, TableEvent, TableState};
use crate::sdui::table::{
    AdvancedSearch, AdvancedSearchPanel, BarFilter, BatchTextFilter, CompositeFilter, CustomFilter,
    DateFilter, DateRangeFilter, FilterBar, FilterOption, FilterState, FilterTier, FiltersLayout,
    NumberRangeFilter, QueryFilter, SelectFilter, Table, TableFilter, TernaryFilter, TextColumn,
    TextFilter,
};
use crate::sdui::{ComponentEvent, ComponentOperation, Schema, SchemaComponentExt, TextInput};
use serde_json::{Value, json};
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
        json!({"id": 1, "name": "Alice", "status": "open", "amount": 150, "birthday": "1995-05-01"}),
        json!({"id": 2, "name": "Bob", "status": "closed", "amount": 400, "birthday": "1992-08-20"}),
        json!({"id": 3, "name": "Carol", "status": "open", "amount": 220, "birthday": "1998-01-11"}),
    ]
}

fn sample_advanced_search() -> AdvancedSearch {
    let batch_lookup = CompositeFilter::make("member_lookup")
        .radio()
        .option(
            BatchTextFilter::make("usernames")
                .label("会员账号")
                .max_items(10_000),
        )
        .option(
            BatchTextFilter::make("user_ids")
                .label("会员ID")
                .max_items(10_000),
        );
    AdvancedSearch::new()
        .title("高级搜索")
        .section("会员基本信息", |s| {
            s.columns(2)
                .full_width(batch_lookup)
                .filter(TextFilter::make("name").label("姓名").contains())
                .filter(SelectFilter::make("status").label("状态").options([
                    FilterOption::new("open", "正常"),
                    FilterOption::new("closed", "已关闭"),
                ]))
                .filter(DateFilter::make("birthday").label("生日"))
        })
        .section("其他信息", |s| {
            s.description("最多只能选择一张表").tabs("extra", |t| {
                t.tab("注册登录信息", |g| {
                    g.columns(2)
                        .filter(DateRangeFilter::make("registered_at").label("注册时间"))
                        .filter(TextFilter::make("register_ip").label("注册IP"))
                })
                .tab("财务信息", |g| {
                    g.columns(2).filter(
                        NumberRangeFilter::make("amount")
                            .label("累计金额")
                            .unit("元"),
                    )
                })
            })
        })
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

    let single_date = DateFilter::make("birthday").label("Birthday");
    assert_eq!(single_date.keys(), vec!["birthday"]);

    let batch = BatchTextFilter::make("accounts").label("Accounts");
    assert_eq!(batch.keys(), vec!["accounts"]);
    assert_eq!(batch.off_url_keys(), vec!["accounts"]);

    assert!(SelectFilter::make("role").advanced().is_advanced());
    assert!(TernaryFilter::make("active").advanced().is_advanced());
    assert!(DateRangeFilter::make("created").advanced().is_advanced());
    assert!(
        CustomFilter::make(
            "custom",
            ["x"],
            Schema::new().component(TextInput::make("x"))
        )
        .advanced()
        .is_advanced()
    );

    let mut state = TableState::new("items", Arc::new(MemoryRecords::new([]))).declare(
        crate::sdui::table::TableCapabilities::new()
            .filters(["email", "price_min", "price_max", "birthday"])
            .off_url_filters(["accounts"]),
    );
    state.read_location(
        "/items",
        Some("items_f_email=%20alice%20&items_f_price_min=100&items_f_birthday=1995-05-01"),
    );
    let render = Render::empty();
    let p_email = crate::sdui::table::PreparedFilter::new(&state, render.ctx(), exact.keys());
    assert_eq!(exact.summary(&p_email).as_deref(), Some("alice"));
    assert_eq!(exact.indicator(&p_email).as_deref(), Some("Email: alice"));

    let p_date = crate::sdui::table::PreparedFilter::new(&state, render.ctx(), single_date.keys());
    assert_eq!(single_date.summary(&p_date).as_deref(), Some("1995-05-01"));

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
fn select_filter_searchable_and_legacy_fc_fm_url_params_are_ignored_and_cleaned() {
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

    let mut ts = TableState::new("orders", Arc::new(MemoryRecords::new(sample_rows())))
        .declare(crate::sdui::table::TableCapabilities::new().filters(["status"]));
    ts.read_location(
        "/orders",
        Some("orders_f_status=open&orders_fc=%5B%7B%22field%22%3A%22amount%22%7D%5D&orders_fm=any"),
    );
    assert_eq!(ts.query().filter_str("status"), Some("open"));
    let next_url = ts.page_url(2);
    assert!(next_url.contains("orders_f_status=open"), "{next_url}");
    assert!(next_url.contains("orders_page=2"), "{next_url}");
    assert!(!next_url.contains("orders_fc"), "{next_url}");
    assert!(!next_url.contains("orders_fm"), "{next_url}");
}

#[tokio::test]
async fn bar_layout_renders_basic_bar_drawer_advanced_search_and_active_chips() {
    let make_table = |state: &TableState| {
        let bar = FilterBar::new()
            .basic(
                TextFilter::make("name")
                    .label("Name")
                    .placeholder("Search name"),
            )
            .basic(
                SelectFilter::make("region")
                    .label("Region")
                    .options([FilterOption::new("eu", "EU")]),
            )
            .advanced(NumberRangeFilter::make("amount").label("Amount"))
            .advanced_search(sample_advanced_search())
            .with_columns(3);
        Table::make(state)
            .column(TextColumn::make("name"))
            .filter_bar(bar)
    };

    let init = TableState::new("orders", Arc::new(MemoryRecords::new(sample_rows())));
    let capabilities = make_table(&init).capabilities();
    assert!(capabilities.allows_filter("name"));
    assert!(capabilities.allows_filter("amount_min"));
    assert!(capabilities.allows_filter("birthday"));
    assert!(capabilities.is_off_url_filter("usernames"));
    assert!(capabilities.is_off_url_filter("user_ids"));

    let mut state = init.declare(capabilities);
    state.read_location(
        "/orders",
        Some("orders_f_name=Alice&orders_f_birthday=1995-05-01"),
    );
    state.load().await;

    let ctx = Render::empty();
    let html = strip_kx_anchors(&make_table(&state).render_schema_to_string(&ctx.ctx()));

    assert!(html.contains("class=\"kxed-bar-filter-scope\""), "{html}");
    assert!(html.contains("class=\"kxed-bar-filter\""), "{html}");
    // 主行字段标签只给读屏器：控件用标题当占位，自带占位挪到悬停提示，下拉未选时显示标题而不是「全部」。
    assert!(html.contains("title=\"Search name\""), "{html}");
    assert!(html.contains("placeholder=\"Name\""), "{html}");
    assert!(!bar_row(&html).contains("placeholder=\"Search name\""));
    assert!(html.contains("data-kxed-label=\"Region\""), "{html}");
    assert!(
        html.contains("kxed-query-filter-advanced-trigger"),
        "{html}"
    );
    assert!(html.contains("class=\"kxed-bar-filter-drawer\""), "{html}");
    assert!(html.contains("class=\"kxed-advanced-search\""), "{html}");
    assert!(html.contains("会员基本信息"), "{html}");
    assert!(html.contains("注册登录信息"), "{html}");
    assert!(html.contains("财务信息"), "{html}");
    assert!(html.contains("kxed-filter-composite-radio"), "{html}");
    assert!(!html.contains("kxed-filter-builder"), "{html}");
    assert!(html.contains("class=\"kxed-filter-chips\""), "{html}");
    assert!(
        html.contains("class=\"kxed-filter-chip-label\">生日</span>"),
        "{html}"
    );
    assert!(
        html.contains("class=\"kxed-filter-chip-value\">1995-05-01</span>"),
        "{html}"
    );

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

#[tokio::test]
async fn light_and_query_layouts_and_standalone_advanced_search_panel_work() {
    let make_light = |state: &TableState| {
        Table::make(state)
            .column(TextColumn::make("name"))
            .filter(TextFilter::make("name").label("Name"))
            .advanced_search(sample_advanced_search())
            .filters_layout(FiltersLayout::Light)
    };
    let init = TableState::new("orders", Arc::new(MemoryRecords::new(sample_rows())));
    let cap = make_light(&init).capabilities();
    let mut state = init.declare(cap);
    state.read_location("/orders", None);
    state.load().await;
    let ctx = Render::empty();
    let html = strip_kx_anchors(&make_light(&state).render_schema_to_string(&ctx.ctx()));
    assert!(html.contains("class=\"kxed-light-filter\""), "{html}");
    assert!(
        html.contains("kxed-query-filter-advanced-trigger"),
        "{html}"
    );
    assert!(html.contains("class=\"kxed-bar-filter-drawer\""), "{html}");

    // 独立摆放的 AdvancedSearchPanel（内联模式）与 BarFilter 共享同一个 FilterState。
    let f_state = FilterState::new("members");
    let bar = BarFilter::make(&f_state).basic(
        SelectFilter::make("status")
            .label("状态")
            .options([FilterOption::new("open", "正常")]),
    );
    let panel = AdvancedSearchPanel::make(&f_state, sample_advanced_search().inline())
        .with_active_chips(true);
    let merged_caps = bar.capabilities().merge(panel.capabilities());
    let mut f_state = f_state.declare(merged_caps);
    f_state.read_location("/members", None);
    assert_eq!(
        f_state.apply_event(&update("field:$table.members.draft_status", json!("open"))),
        TableEvent::Unchanged
    );
    assert_eq!(
        f_state.apply_event(&update(
            "field:$table.members.draft_usernames",
            json!("u1,u2,u3")
        )),
        TableEvent::Unchanged
    );
    assert_eq!(
        f_state.apply_event(&call_params(
            "$table.members.$filters",
            vec![json!(FILTER_SUBMIT)]
        )),
        TableEvent::Reload
    );
    let url = f_state.url();
    assert!(url.contains("members_f_status=open"), "{url}");
    assert!(
        url.contains("members_fref="),
        "off_url batch should use fref: {url}"
    );
    assert!(
        !url.contains("u1,u2,u3"),
        "off_url batch must not leak into URL: {url}"
    );

    let panel_html = strip_kx_anchors(
        &AdvancedSearchPanel::make(&f_state, sample_advanced_search().inline())
            .with_active_chips(true)
            .render_to_string(),
    );
    assert!(
        panel_html.contains("class=\"kxed-advanced-search-card\""),
        "{panel_html}"
    );
    assert!(
        panel_html.contains("class=\"kxed-filter-chips\""),
        "{panel_html}"
    );
}

#[tokio::test]
async fn batch_text_filter_off_url_preserves_values_across_pagination_and_viewer_isolation() {
    let rows: Vec<Value> = (1..=30)
        .map(|i| json!({"id": i, "account": format!("acc_{i:04}")}))
        .collect();
    let search = AdvancedSearch::new().section("批量查询", |s| {
        s.full_width(BatchTextFilter::make("accounts").label("会员账号"))
    });
    let caps = search.capabilities();

    let alice = crate::sdui::Viewer::authenticated("alice").with_tenant("t1");
    let bob = crate::sdui::Viewer::authenticated("bob").with_tenant("t1");

    let mut state = TableState::new("members", Arc::new(MemoryRecords::new(rows.clone())))
        .with_defaults(crate::sdui::table::TableQuery::new().with_per_page(10))
        .declare(caps.clone())
        .with_viewer_scope(crate::sdui::table::viewer_scope(&alice));
    state.read_location("/members", None);

    let batch_input = (1..=15)
        .map(|i| format!("acc_{i:04}"))
        .collect::<Vec<_>>()
        .join(",");
    assert_eq!(
        state.apply_event(&update(
            "field:$table.members.draft_accounts",
            json!(batch_input.clone())
        )),
        TableEvent::Unchanged
    );
    assert_eq!(
        state.apply_event(&call_params(
            "$table.members.$filters",
            vec![json!(FILTER_SUBMIT)]
        )),
        TableEvent::Reload
    );

    // 翻到第 2 页链接仍携带短句柄 fref，而不把整段批量文本拼进 URL。
    let page2_url = state.page_url(2);
    assert!(page2_url.contains("members_fref="), "{page2_url}");
    assert!(page2_url.contains("members_page=2"), "{page2_url}");
    assert!(!page2_url.contains("acc_0001"), "{page2_url}");

    let query_str = page2_url.split_once('?').map(|(_, q)| q);
    let mut remounted = TableState::new("members", Arc::new(MemoryRecords::new(rows.clone())))
        .with_defaults(crate::sdui::table::TableQuery::new().with_per_page(10))
        .declare(caps.clone())
        .with_viewer_scope(crate::sdui::table::viewer_scope(&alice));
    remounted.read_location("/members", query_str);
    assert!(!remounted.has_missing_filter_ref());
    assert_eq!(remounted.query().page(), 2);
    assert_eq!(
        remounted
            .query()
            .filter_batch("accounts", 10_000)
            .unwrap()
            .len(),
        15
    );

    // 另一用户拿着相同 fref 链接无法读取 alice 的快照，并标记 missing_filter_ref。
    let mut other = TableState::new("members", Arc::new(MemoryRecords::new(rows)))
        .declare(caps)
        .with_viewer_scope(crate::sdui::table::viewer_scope(&bob));
    other.read_location("/members", query_str);
    assert!(other.has_missing_filter_ref());
    assert!(other.query().filter("accounts").is_none());
}

#[tokio::test]
async fn a_filter_bar_without_a_layout_follows_the_host_default_and_an_explicit_one_wins() {
    let mut state = TableState::new("orders", Arc::new(MemoryRecords::new(sample_rows())));
    state.load().await;
    let layouts = [
        FiltersLayout::Bar,
        FiltersLayout::Query,
        FiltersLayout::Light,
    ];
    for host in layouts {
        for explicit in std::iter::once(None).chain(layouts.map(Some)) {
            let mut bar = FilterBar::new().basic(TextFilter::make("name").label("Name"));
            if let Some(layout) = explicit {
                bar = bar.layout(layout);
            }
            let table = Table::make(&state)
                .column(TextColumn::make("name"))
                .filter_bar(bar)
                .filters_layout_or(host);
            let html = strip_kx_anchors(&table.render_schema_to_string(&Render::empty().ctx()));
            let expected = explicit.unwrap_or(host);
            for (layout, marker) in [
                (FiltersLayout::Bar, "class=\"kxed-bar-filter\""),
                (FiltersLayout::Light, "kxed-light-filter-label"),
                (FiltersLayout::Query, "kxed-query-filter-main"),
            ] {
                assert_eq!(
                    html.contains(marker),
                    layout == expected,
                    "{marker}: {html}"
                );
            }
        }
    }
}

#[tokio::test]
async fn light_layout_renders_the_advanced_modal_trigger() {
    for basic in [true, false] {
        for advanced in [true, false] {
            let make = |state: &TableState| {
                let mut table = Table::make(state)
                    .column(TextColumn::make("name"))
                    .filters_layout(FiltersLayout::Light);
                if basic {
                    table = table.filter(TextFilter::make("name").label("Name"));
                }
                if advanced {
                    table = table.advanced_search(sample_advanced_search());
                }
                table
            };
            let init = TableState::new("orders", Arc::new(MemoryRecords::new(sample_rows())));
            let cap = make(&init).capabilities();
            let mut state = init.declare(cap);
            state.read_location("/orders", None);
            state.load().await;
            let html =
                strip_kx_anchors(&make(&state).render_schema_to_string(&Render::empty().ctx()));
            assert_eq!(
                html.contains("class=\"kxed-light-filter\""),
                basic || advanced,
                "{html}"
            );
            assert_eq!(
                html.contains("kxed-query-filter-advanced-trigger"),
                advanced,
                "{html}"
            );
            assert_eq!(
                html.contains("class=\"kxed-bar-filter-drawer\""),
                advanced,
                "{html}"
            );
        }
    }
}
