use super::support::{Render, bar_row, update};
use crate::sdui::table::query::{SortDirection, TableQuery, TableSort};
use crate::sdui::table::records::MemoryRecords;
use crate::sdui::table::state::{TableEvent, TableState};
use crate::sdui::table::{
    DateRangeFilter, FILTER_RESET, FILTER_SUBMIT, FilterOption, FiltersLayout, NumberRangeFilter,
    SelectFilter, Table, TernaryFilter, TextColumn,
};
use crate::sdui::{ComponentEvent, ComponentOperation, SchemaComponentExt};
use serde_json::{Value, json};
use std::sync::Arc;

fn rows() -> Vec<Value> {
    vec![
        json!({"id": 1, "name": "Ada", "team": "core", "archived": false, "role": "admin"}),
        json!({"id": 2, "name": "Brian", "team": "core", "archived": true, "role": "member"}),
        json!({"id": 3, "name": "Cleo", "team": "edge", "archived": false, "role": "member"}),
    ]
}

fn table(state: &TableState, layout: FiltersLayout) -> Table {
    Table::make(state)
        .column(TextColumn::make("name"))
        .filter(SelectFilter::make("team").label("Team").options([
            FilterOption::new("core", "Core"),
            FilterOption::plain("edge"),
        ]))
        .filter(TernaryFilter::make("archived").label("Archived"))
        .filter(
            SelectFilter::make("role")
                .label("Role")
                .options([FilterOption::plain("admin")]),
        )
        .filter(DateRangeFilter::make("joined").label("Joined"))
        .filters_layout(layout)
        .visible_filter_count(2)
}

async fn users(layout: FiltersLayout, defaults: TableQuery, query: Option<&str>) -> TableState {
    let state =
        TableState::new("users", Arc::new(MemoryRecords::new(rows()))).with_defaults(defaults);
    let capabilities = table(&state, layout).capabilities();
    let mut state = state.declare(capabilities);
    state.read_location("/users", query);
    state.load().await;
    state
}

fn call(target: &str, param: &str) -> ComponentEvent {
    ComponentEvent {
        target: target.to_string(),
        payload: json!({"params": [param]}),
        operation: ComponentOperation::Call {
            params: vec![json!(param)],
            metadata: Value::Null,
        },
    }
}

fn html(state: &TableState, layout: FiltersLayout) -> String {
    let context = Render::empty();
    super::support::strip_kx_anchors(&table(state, layout).render_schema_to_string(&context.ctx()))
}

#[tokio::test]
async fn query_layout_folds_filters_beyond_the_visible_count() {
    let state = users(FiltersLayout::Query, TableQuery::new(), None).await;
    let html = html(&state, FiltersLayout::Query);

    assert!(html.contains(
        "id=\"kxed-query-filter-users\" class=\"kxed-query-filter\" tabindex=\"-1\" role=\"search\""
    ));
    assert_eq!(
        html.matches("class=\"kxed-query-filter-cell\" hidden")
            .count(),
        2
    );
    assert_eq!(html.matches("class=\"kxed-query-filter-cell\">").count(), 2);
    assert!(html.contains("data-livecell-model=\"field:$table.users.draft_team\""));
    assert!(
        !html.contains("field:$table.users.f_team"),
        "查询表单的控件只写草稿"
    );
    assert!(html.contains("aria-controls=\"kxed-query-filter-users\" aria-expanded=\"false\""));
    assert!(html.contains("<span>Expand</span>"));
    assert!(!html.contains("kxed-filter-mode-switch"));
    assert!(html.contains("data-livecell-click=\"$table.users.$filters\" data-livecell-params=\"[&quot;submit&quot;]\""));
    assert!(html.contains("data-livecell-params=\"[&quot;reset&quot;]\""));
    assert!(!html.contains("kxed-table-filter-panel"));
    assert!(!html.contains("kxed-table-filter-indicator"));
}

#[tokio::test]
async fn the_date_range_filter_asks_for_a_start_and_an_end_date() {
    let state = users(FiltersLayout::Query, TableQuery::new(), None).await;
    let html = html(&state, FiltersLayout::Query);

    assert!(html.contains("placeholder=\"Start date\""), "{html}");
    assert!(html.contains("placeholder=\"End date\""), "{html}");
    assert!(!html.contains("placeholder=\"YYYY-MM-DD\""), "{html}");
}

/// 窄屏：表单收成抽屉，工具条里的「筛选」按钮带已生效条数；开合在 field store 里，服务端渲染不会把已打开的抽屉盖回去。
#[tokio::test]
async fn the_query_form_is_also_a_drawer_opened_from_a_toolbar_button_with_the_active_count() {
    let state = users(
        FiltersLayout::Query,
        TableQuery::new(),
        Some("users_f_team=core&users_f_role=admin"),
    )
    .await;
    let closed = html(&state, FiltersLayout::Query);

    assert!(closed.contains("x-data=\"kxedDrawer("));
    assert!(closed.contains("x-on:click=\"kxedSet(true)\""));
    assert!(closed.contains("<span class=\"kxed-query-filter-count\">2</span>"));
    assert_eq!(
        closed.matches("x-show=\"kxedOpen()\" x-cloak=\"\"").count(),
        2,
        "抽屉与遮罩收起时盖住"
    );
    assert!(closed.contains("class=\"kxed-query-filter-backdrop\" x-on:click=\"kxedSet(false)\""));
    assert!(closed.contains("x-ref=\"kxedDrawerBackdrop\""), "{closed}");
    assert!(closed.contains("x-bind:data-kxed-open=\"kxedOpen()\""));
    assert!(!closed.contains(" data-kxed-open=\"true\""), "{closed}");
    assert!(closed.contains("x-on:keydown.escape.window=\"kxedEscape($event)\""));
    assert!(closed.contains("x-on:keydown.tab.window=\"kxedTrap($event)\""));
    assert!(closed.contains("&quot;media&quot;:&quot;(width &lt; 36rem)&quot;"));
    let toolbar = closed.find("kxed-table-toolbar").expect("toolbar");
    let trigger = closed.find("kxed-query-filter-trigger").expect("trigger");
    assert!(toolbar < trigger, "入口在工具条里，与搜索框同排");

    let opened = Render::new(json!({"$drawer": {"users-filters": true}}));
    let html = table(&state, FiltersLayout::Query).render_schema_to_string(&opened.ctx());
    assert!(
        !html.contains("x-cloak=\"\" x-on:click=\"kxedSet(false)\""),
        "store 记着已打开：{html}"
    );
    assert!(!html.contains("x-cloak=\"\" x-on:keydown.escape.window=\"kxedEscape($event)\""));
    assert!(html.contains("type=\"hidden\" value=\"true\""));
    assert!(html.contains(" data-kxed-open=\"true\""), "{html}");
}

#[tokio::test]
async fn expanding_the_query_form_reveals_every_filter() {
    let mut state = users(FiltersLayout::Query, TableQuery::new(), None).await;
    let event = update("field:$table.users.filters_open", json!(true));
    assert_eq!(state.apply_event(&event), TableEvent::Unchanged);
    assert!(state.is_filters_open());

    let html = html(&state, FiltersLayout::Query);
    assert!(!html.contains("class=\"kxed-query-filter-cell\" hidden"));
    assert!(html.contains("aria-expanded=\"true\""));
    assert!(html.contains("<span>Collapse</span>"));
    assert!(state.matches_location(), "展开状态不进 URL");
}

#[tokio::test]
async fn drafts_wait_for_the_submit_action() {
    let mut state = users(FiltersLayout::Query, TableQuery::new(), None).await;
    let draft = update("field:$table.users.draft_team", json!("edge"));
    assert_eq!(state.apply_event(&draft), TableEvent::Unchanged);
    assert_eq!(state.query().filter("team"), None, "草稿不改查询");
    assert_eq!(state.filter_draft("team"), Some(&json!("edge")));
    let query_html = html(&state, FiltersLayout::Query);
    assert!(!query_html.contains("<select"), "{query_html}");
    assert!(
        query_html
            .contains("aria-selected=\"true\" data-kxed-label=\"edge\" data-kxed-value=\"edge\"")
    );

    let undeclared = update("field:$table.users.draft_secret", json!("x"));
    assert_eq!(state.apply_event(&undeclared), TableEvent::Unchanged);
    assert_eq!(state.filter_draft("secret"), None, "未声明的键不进草稿");

    let submit = call("$table.users.$filters", FILTER_SUBMIT);
    assert_eq!(state.handle_event(&submit).await, TableEvent::Reload);
    assert_eq!(state.query().filter("team"), Some(&json!("edge")));
    assert!(!state.has_drafts());
    assert_eq!(state.url_for(state.query()), "/users?users_f_team=edge");
    assert_eq!(state.records().len(), 1);
}

#[tokio::test]
async fn reset_restores_the_default_filters_and_drops_drafts() {
    let defaults = TableQuery::new().with_filter("archived", json!(false));
    let mut state = users(FiltersLayout::Query, defaults, Some("users_f_team=core")).await;
    let draft = update("field:$table.users.draft_role", json!("admin"));
    assert_eq!(state.apply_event(&draft), TableEvent::Unchanged);

    let reset = call("$table.users.$filters", FILTER_RESET);
    assert_eq!(state.apply_event(&reset), TableEvent::Reload);
    assert_eq!(state.query().filter("team"), None);
    assert_eq!(state.query().filter("archived"), Some(&json!(false)));
    assert_eq!(state.filter_draft("role"), None);
    assert_eq!(state.url_for(state.query()), "/users");
}

#[tokio::test]
async fn few_filters_hug_the_action_buttons_while_many_fill_the_grid() {
    let state = users(FiltersLayout::Query, TableQuery::new(), None).await;
    let many = html(&state, FiltersLayout::Query);
    assert!(!many.contains("data-fit"), "{many}");

    let few = Table::make(&state)
        .column(TextColumn::make("name"))
        .filter(TernaryFilter::make("archived").label("Archived"))
        .filters_layout(FiltersLayout::Query);
    let context = Render::empty();
    let few = few.render_schema_to_string(&context.ctx());
    assert!(few.contains("data-columns=\"1\""), "{few}");
    assert!(few.contains("data-fit"), "{few}");
}

#[tokio::test]
async fn the_number_range_filter_takes_numbers_and_flags_an_inverted_range() {
    let state = TableState::new("users", Arc::new(MemoryRecords::new(rows())));
    let build = |state: &TableState| {
        Table::make(state)
            .column(TextColumn::make("name"))
            .filter(NumberRangeFilter::make("amount").label("Amount"))
            .filters_layout(FiltersLayout::Query)
    };
    let capabilities = build(&state).capabilities();
    let mut state = state.declare(capabilities);
    state.read_location("/users", Some("users_f_amount_min=9&users_f_amount_max=3"));
    state.load().await;
    let context = Render::empty();
    let html = build(&state).render_schema_to_string(&context.ctx());
    assert_eq!(html.matches("type=\"number\"").count(), 2, "{html}");
    assert_eq!(html.matches("aria-invalid=\"true\"").count(), 2, "{html}");
}

#[tokio::test]
async fn reset_also_restores_the_default_sort() {
    let defaults = TableQuery::new().with_sort(TableSort::descending("name"));
    let state =
        TableState::new("users", Arc::new(MemoryRecords::new(rows()))).with_defaults(defaults);
    let capabilities = Table::make(&state)
        .column(TextColumn::make("name").sortable())
        .column(TextColumn::make("team").sortable())
        .capabilities();
    let mut state = state.declare(capabilities);
    state.read_location("/users", Some("users_sort=team"));
    assert!(state.query().sort_direction("team").is_some());

    let reset = call("$table.users.$filters", FILTER_RESET);
    assert_eq!(state.apply_event(&reset), TableEvent::Reload);
    assert_eq!(state.query().sort_direction("team"), None);
    assert_eq!(
        state.query().sort_direction("name"),
        Some(SortDirection::Descending)
    );
    assert_eq!(state.url_for(state.query()), "/users");
}

#[tokio::test]
async fn another_tables_filter_action_is_ignored() {
    let mut state = users(FiltersLayout::Query, TableQuery::new(), None).await;
    let submit = call("$table.orders.$filters", FILTER_SUBMIT);
    assert_eq!(state.apply_event(&submit), TableEvent::Ignored);
}

#[tokio::test]
async fn light_layout_summarises_each_filter_and_clears_one_at_a_time() {
    let query = Some("users_f_team=core&users_f_archived=true");
    let state = users(FiltersLayout::Light, TableQuery::new(), query).await;
    let html = html(&state, FiltersLayout::Light);

    assert!(html.contains("class=\"kxed-light-filter\" role=\"group\" aria-label=\"Filters\""));
    assert!(html.contains("<span class=\"kxed-light-filter-label\">Team</span><span class=\"kxed-light-filter-value\">Core</span>"));
    assert!(html.contains("<span class=\"kxed-light-filter-value\">Yes</span>"));
    assert!(
        html.contains(
            "<span class=\"kxed-light-filter-label\">Role</span><span class=\"kxed-light-filter-chevron\" aria-hidden=\"true\"><svg"
        ),
        "未生效的筛选只显示字段名和下拉箭头"
    );
    assert!(html.contains("aria-label=\"Clear Team\" data-livecell-navigate=\"\" href=\"/users?users_f_archived=true\""));
    assert!(!html.contains("aria-label=\"Clear Role\""));
    assert!(html.contains(">Clear filters</a>"));
    assert!(html.contains("aria-controls=\"kxed-light-filter-users-0\""));
    assert!(html.contains("aria-expanded=\"false\" aria-haspopup=\"dialog\""));
    assert!(html.contains("data-livecell-model=\"field:$table.users.draft_team\""));
    assert!(html.contains(">Apply</button>"));
    assert!(
        !html.contains("kxed-table-filter-indicator"),
        "浮层筛选自己显示当前值"
    );
}

#[tokio::test]
async fn light_layout_without_active_filters_has_no_clear_all() {
    let state = users(FiltersLayout::Light, TableQuery::new(), None).await;
    let html = html(&state, FiltersLayout::Light);
    assert!(!html.contains("kxed-light-filter-value"));
    assert!(!html.contains(">Clear filters</a>"));
}

fn folding_table(state: &TableState) -> Table {
    Table::make(state)
        .column(TextColumn::make("name"))
        .filter(
            SelectFilter::make("role")
                .label("Role")
                .placeholder("Members")
                .without_empty()
                .options([FilterOption::plain("admin")]),
        )
        .filter(
            SelectFilter::make("team")
                .label("Team")
                .advanced()
                .options([
                    FilterOption::new("core", "Core"),
                    FilterOption::plain("edge"),
                ]),
        )
        .filter(TernaryFilter::make("archived").label("Archived").advanced())
        .filters_layout(FiltersLayout::Light)
}

async fn folding_html(query: Option<&str>) -> String {
    let state = TableState::new("users", Arc::new(MemoryRecords::new(rows())));
    let capabilities = folding_table(&state).capabilities();
    let mut state = state.declare(capabilities);
    state.read_location("/users", query);
    state.load().await;
    let context = Render::empty();
    super::support::strip_kx_anchors(&folding_table(&state).render_schema_to_string(&context.ctx()))
}

/// Light 布局把 `.advanced()` 的筛选收进「展开」，已生效的照常露出；去掉空项的下拉不选时用弱化色交代默认范围。
#[tokio::test]
async fn light_layout_folds_advanced_filters_and_shows_the_idle_scope() {
    let folded = folding_html(None).await;
    assert!(folded.contains("<span class=\"kxed-light-filter-label\">Role</span><span class=\"kxed-light-filter-value\" data-kxed-idle=\"true\">Members</span>"), "{folded}");
    assert!(!folded.contains(">Team</span>"), "{folded}");
    assert!(!folded.contains(">Archived</span>"), "{folded}");
    assert!(
        folded.contains("aria-expanded=\"false\" aria-controls=\"kxed-light-filter-bar-users\""),
        "{folded}"
    );
    assert!(folded.contains("data-livecell-update-value=\"true\"><span class=\"kxed-light-filter-label\">Expand</span>"), "{folded}");

    let applied = folding_html(Some("users_f_team=core")).await;
    assert!(applied.contains("<span class=\"kxed-light-filter-label\">Team</span><span class=\"kxed-light-filter-value\">Core</span>"), "{applied}");
    assert!(!applied.contains(">Archived</span>"), "{applied}");
}

#[tokio::test]
async fn panel_layout_deduplicates_matching_custom_filter_label() {
    use crate::sdui::{ClosureCtx, CustomFilter, Schema, TextInput};

    let state = users(FiltersLayout::Panel, TableQuery::new(), None).await;
    let table = Table::make(&state)
        .filters_layout(FiltersLayout::Panel)
        .filter(CustomFilter::bound("对象", ["entity"], |filter| {
            Schema::new().component(TextInput::make(filter.field_name("entity")).label("对象"))
        }));
    let html = table.render_schema_to_string(&ClosureCtx::empty());
    assert_eq!(
        html.matches("<!--kx:t-->对象<!--/kx:t-->").count(),
        1,
        "{html}"
    );
}

#[tokio::test]
async fn searchable_table_merges_search_into_query_card_and_supports_composite_and_units() {
    use crate::sdui::table::{CompositeFilter, NumberRangeFilter, TextFilter};

    let rows = vec![
        json!({"id": 1, "name": "Ada", "email": "ada@example.com", "score": 90}),
        json!({"id": 2, "name": "Brian", "email": "brian@example.com", "score": 40}),
    ];
    let build = |state: &TableState| {
        Table::make(state)
            .searchable()
            .search_label("关键词")
            .search_placeholder("搜索姓名或邮箱")
            .column(TextColumn::make("name").searchable())
            .filter(
                CompositeFilter::make("dim")
                    .option(TextFilter::make("name").label("姓名"))
                    .option(TextFilter::make("email").label("邮箱")),
            )
            .filter(NumberRangeFilter::make("score").label("积分").unit("分"))
            .filters_layout(FiltersLayout::Query)
    };
    let init = TableState::new("users", Arc::new(MemoryRecords::new(rows)));
    let caps = build(&init).capabilities();
    let mut state = init.declare(caps);
    state.read_location("/users", None);
    state.load().await;

    let rendered = super::support::strip_kx_anchors(
        &build(&state).render_schema_to_string(&Render::empty().ctx()),
    );
    assert!(
        rendered.contains("kxed-query-filter-cell-search"),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "<div class=\"kxed-input-wrap\"><span class=\"kxed-query-search-icon\" aria-hidden=\"true\"><svg"
        ),
        "查询卡的搜索格与工具条一样带放大镜：{rendered}"
    );
    assert!(
        !rendered.contains("field:$table.users.search"),
        "{rendered}"
    );
    assert_eq!(
        rendered.matches("field:$table.users.draft_search").count(),
        1,
        "{rendered}"
    );
    assert!(rendered.contains("kxed-filter-composite"), "{rendered}");
    assert!(
        rendered.contains("kxed-filter-number-affix\">分</span>"),
        "{rendered}"
    );

    // 搜索词进入草稿 -> 提交生效 -> 重置清掉。
    assert_eq!(
        state.apply_event(&update("field:$table.users.draft_search", json!("Ada"))),
        TableEvent::Unchanged
    );
    assert_eq!(state.effective_search(), "Ada");
    assert_eq!(
        state.apply_event(&call("$table.users.$filters", FILTER_SUBMIT)),
        TableEvent::Reload
    );
    assert_eq!(state.query().search(), "Ada");
    assert_eq!(state.clear_search_url(), "/users");
    assert!(
        !rendered.contains("kxed-query-search-clear"),
        "空搜索框不出现清除键: {rendered}"
    );
    let searched = build(&state).render_schema_to_string(&Render::empty().ctx());
    assert!(
        searched.contains("class=\"kxed-close-button kxed-query-search-clear\"")
            && searched.contains("href=\"/users\""),
        "有搜索词时出现指向清除地址的清除键: {searched}"
    );

    // 复合维度切到「邮箱」时自动清掉「姓名」草稿。
    state.apply_event(&update("field:$table.users.draft_name", json!("Ada")));
    assert_eq!(state.filter_draft("name"), Some(&json!("Ada")));
    state.apply_event(&update("field:$table.users.composite_dim", json!(1)));
    assert_eq!(state.composite_dim("dim"), Some(1));
    assert_eq!(state.filter_draft("name"), Some(&Value::Null));

    assert_eq!(
        state.apply_event(&call("$table.users.$filters", FILTER_RESET)),
        TableEvent::Reload
    );
    assert_eq!(state.query().search(), "");
    assert_eq!(state.composite_dim("dim"), None);
}

#[tokio::test]
async fn bar_text_and_select_use_labels_as_placeholders() {
    use crate::sdui::table::{FilterBar, TextFilter};
    for (text, hint, select) in [
        ("Name", "Search names", "Region"),
        ("姓名", "请输入姓名", "地区"),
        ("اسم", "البحث", "المنطقة"),
    ] {
        for query in [None, Some("orders_f_name=a")] {
            let make = |state: &TableState| {
                Table::make(state)
                    .column(TextColumn::make("name"))
                    .filter_bar(
                        FilterBar::new()
                            .basic(TextFilter::make("name").label(text).placeholder(hint))
                            .basic(
                                SelectFilter::make("region")
                                    .label(select)
                                    .options([FilterOption::new("eu", "EU")]),
                            ),
                    )
            };
            let init = TableState::new("orders", Arc::new(MemoryRecords::new(rows())));
            let caps = make(&init).capabilities();
            let mut state = init.declare(caps);
            state.read_location("/orders", query);
            state.load().await;
            let html = make(&state).render_schema_to_string(&Render::empty().ctx());
            assert!(html.contains(&format!("title=\"{hint}\"")), "{html}");
            assert!(html.contains(&format!("placeholder=\"{text}\"")), "{html}");
            assert!(!bar_row(&html).contains(&format!("placeholder=\"{hint}\"")));
            assert!(
                html.contains(&format!("data-kxed-label=\"{select}\"")),
                "{html}"
            );
        }
    }
}
