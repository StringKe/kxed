use super::support::{Render, users};
use crate::sdui::table::{FilterBar, Table, TextColumn, TextFilter, TextInputColumn};
use crate::sdui::{ClosureCtx, RouteSkeleton, SchemaComponentExt};

async fn render(build: impl FnOnce(Table) -> Table) -> String {
    let state = users(2).await;
    let context = Render::empty();
    super::support::strip_kx_anchors(
        &build(Table::make(&state)).render_schema_to_string(&context.ctx()),
    )
}

#[tokio::test]
async fn width_alignment_and_wrapping_share_one_style_declaration() {
    let html =
        render(|table| table.column(TextColumn::make("name").align_end().width("10rem").wrap()))
            .await;
    assert_eq!(
        html.matches(
            "style=\"text-align:end;width:var(--kxed-col-name, 10rem);white-space:normal\""
        )
        .count(),
        3,
        "一个表头加两行单元格：{html}"
    );
    assert_eq!(html.matches("style=").count(), 4, "另有表格自己的一条");

    let grown = render(|table| table.column(TextColumn::make("name").grow())).await;
    assert!(
        grown.contains("style=\"width:var(--kxed-col-name, 100%)\""),
        "{grown}"
    );
}

/// 变量在每张表上重置：展开行里嵌的表有同名列时，不会继承外层表格被拖过的宽度。
#[tokio::test]
async fn every_column_with_a_width_resets_its_variable_on_the_table_element() {
    let html = render(|table| {
        table
            .column(TextColumn::make("name").width("10rem"))
            .column(TextColumn::make("team.name").width("6rem"))
            .column(TextColumn::make("email"))
    })
    .await;
    assert!(
        html.contains("style=\"--kxed-col-name:initial;--kxed-col-team_2ename:initial\""),
        "{html}"
    );
    assert!(
        html.contains("width:var(--kxed-col-team_2ename, 6rem)"),
        "{html}"
    );
    assert!(!html.contains("--kxed-col-email"), "{html}");
}

#[tokio::test]
async fn a_minimum_width_keeps_the_main_column_readable_and_is_filtered_like_a_width() {
    let html = render(|table| table.column(TextColumn::make("name").min_width("9rem"))).await;
    assert!(html.contains("style=\"min-width:9rem\""));
    assert_eq!(
        html.matches("min-width:9rem").count(),
        3,
        "一个表头加两行单元格"
    );

    let smuggled =
        render(|table| table.column(TextColumn::make("name").min_width("9rem;position:fixed")))
            .await;
    assert!(!smuggled.contains("position:fixed"));
}

#[tokio::test]
async fn a_column_hidden_on_narrow_screens_is_marked_in_header_and_cells_alike() {
    let html = render(|table| {
        table
            .column(TextColumn::make("name").hidden_on_narrow())
            .column(TextColumn::make("team"))
    })
    .await;
    assert_eq!(
        html.matches("kxed-col-narrow-hidden").count(),
        3,
        "一个表头加两行单元格，另一列不带标记"
    );
}

/// 编号列不在词中间断开：`nowrap` 同时关掉单元格缺省的任意位置断词，`wrap` 撤销它。
#[tokio::test]
async fn a_nowrap_column_keeps_its_cells_on_one_line() {
    let html = render(|table| table.column(TextColumn::make("name").nowrap())).await;
    assert!(html.contains("style=\"white-space:nowrap;overflow-wrap:normal\""));
    assert_eq!(
        html.matches("white-space:nowrap").count(),
        3,
        "一个表头加两行单元格"
    );

    let undone = render(|table| table.column(TextColumn::make("name").nowrap().wrap())).await;
    assert!(!undone.contains("nowrap"), "{undone}");
}

#[tokio::test]
async fn a_truncating_column_wraps_every_row_until_wrap_undoes_it() {
    let html = render(|table| table.column(TextColumn::make("name").truncate())).await;
    assert_eq!(
        html.matches("class=\"kxed-table-truncate\"").count(),
        2,
        "{html}"
    );
    assert!(
        html.contains("<span class=\"kxed-table-truncate-text\">row 1</span>"),
        "{html}"
    );

    let start = render(|table| table.column(TextColumn::make("name").truncate_start())).await;
    assert!(
        start.contains("data-kxed-truncate-start><bdi dir=\"ltr\">row 1</bdi></span>"),
        "{start}"
    );
    assert!(start.contains("tabindex=\"0\""), "{start}");

    let undone = render(|table| table.column(TextColumn::make("name").truncate().wrap())).await;
    assert!(!undone.contains("kxed-table-truncate"), "{undone}");
}

#[tokio::test]
async fn a_width_that_could_smuggle_a_declaration_is_dropped() {
    let html = render(|table| {
        table.column(
            TextColumn::make("name")
                .width("10px;position:fixed")
                .align_center(),
        )
    })
    .await;
    assert!(!html.contains("position:fixed"));
    assert!(html.contains("style=\"text-align:center\""));
}

#[tokio::test]
async fn cell_descriptions_wrap_the_value_above_and_below() {
    let html = render(|table| {
        table.column(
            TextColumn::make("name")
                .description_above("Owner")
                .description_below(|_: &crate::sdui::ClosureCtx| String::new()),
        )
    })
    .await;
    assert!(html.contains("<div class=\"kxed-table-description\">Owner</div>row 1</td>"));
    assert_eq!(html.matches("kxed-table-description").count(), 2);
}

#[tokio::test]
async fn monospace_cell_descriptions_are_marked_for_the_mono_font() {
    let html = render(|table| {
        table.column(
            TextColumn::make("name")
                .description_below("game-slug")
                .description_monospace(),
        )
    })
    .await;
    assert!(
        html.contains(
            "row 1<div class=\"kxed-table-description\" data-kxed-monospace>game-slug</div>"
        ),
        "{html}"
    );
}

#[tokio::test]
async fn a_record_url_wraps_display_cells_but_never_an_editable_control() {
    let html = render(|table| {
        table
            .record_url("/users/current")
            .column(TextColumn::make("name"))
            .column(TextInputColumn::make("status"))
    })
    .await;
    assert!(html.contains(
        "<a class=\"kxed-link\" data-kxed-row-link=\"\" data-livecell-navigate=\"\" href=\"/users/current\">row 1</a>"
    ));
    assert!(!html.contains("href=\"/users/current\"><input"));
    assert!(html.contains("data-livecell-model=\"field:$table.users.$edit.status:1\""));
}

/// 首列是辅助列时，`record_title` 把整行链接与窄屏卡片标题挪到主标识列；首列保持纯文本。
#[tokio::test]
async fn record_title_moves_the_row_link_off_the_first_column() {
    let html = render(|table| {
        table
            .record_url("/users/current")
            .stacked_on_narrow()
            .column(TextColumn::make("status"))
            .column(TextColumn::make("name").record_title())
    })
    .await;
    assert!(
        html.contains(
            "<a class=\"kxed-link\" data-kxed-row-link=\"\" data-livecell-navigate=\"\" href=\"/users/current\">row 1</a>"
        ),
        "{html}"
    );
    assert_eq!(html.matches("data-kxed-row-link").count(), 2, "{html}");
    assert_eq!(html.matches("href=\"/users/current\"").count(), 2, "{html}");
    assert_eq!(html.matches("data-stack-title=\"\"").count(), 2, "{html}");
    assert!(
        html.contains("data-label=\"Name\" data-stack-title=\"\""),
        "{html}"
    );
}

#[tokio::test]
async fn a_hidden_title_column_hands_the_row_link_to_the_next_column_that_can_carry_it() {
    let html = render(|table| {
        table
            .record_url("/users/current")
            .column(TextColumn::make("name").record_title().hidden_by_default())
            .column(TextColumn::make("status").filter_link("status"))
            .column(TextColumn::make("id"))
    })
    .await;
    assert_eq!(html.matches("data-kxed-row-link").count(), 2, "{html}");
    assert!(html.contains(">1</a></th>"), "{html}");
}

#[tokio::test]
async fn an_overriding_record_url_keeps_the_declared_skeleton_on_fallback_rows() {
    let over = |table: Table| {
        table
            .record_url_over(
                |ctx: &ClosureCtx<'_>| match ctx.get("status") {
                    Some(status) if status == "open" => "/own".to_owned(),
                    _ => String::new(),
                },
                RouteSkeleton::Detail,
            )
            .column(TextColumn::make("name"))
    };
    let tag = |html: &str, href: &str| {
        let at = html.find(&format!("href=\"{href}\"")).expect(href);
        let tag = &html[html[..at].rfind("<a ").expect("link tag")..];
        tag[..tag.find('>').expect("tag end")].to_owned()
    };

    let declared = render(|table| {
        over(
            table
                .record_url("/declared")
                .record_skeleton(RouteSkeleton::Form),
        )
    })
    .await;
    assert!(tag(&declared, "/own").contains("data-kxed-skeleton=\"detail\""));
    assert!(tag(&declared, "/declared").contains("data-kxed-skeleton=\"form\""));

    let bare = render(|table| over(table.record_url("/declared"))).await;
    assert!(!tag(&bare, "/declared").contains("data-kxed-skeleton"));
}

#[tokio::test]
async fn the_title_cell_of_a_row_entry_is_a_row_header() {
    let linked = |table: Table| {
        table
            .record_url("/users/current")
            .column(TextColumn::make("status"))
            .column(TextColumn::make("name").record_title())
    };
    let html = render(linked).await;
    assert_eq!(
        html.matches("<th scope=\"row\" class=\"kxed-table-cell\"><a ")
            .count(),
        2,
        "{html}"
    );
    assert_eq!(html.matches("scope=\"row\"").count(), 2, "{html}");
    assert_eq!(html.matches("</a></th>").count(), 2, "{html}");

    let stacked = render(|table| linked(table).stacked_on_narrow()).await;
    assert_eq!(stacked.matches("scope=\"row\"").count(), 2, "{stacked}");
    assert_eq!(stacked.matches("</a></th>").count(), 2, "{stacked}");

    let clicked =
        render(|table| table.record_action("open").column(TextColumn::make("name"))).await;
    assert_eq!(clicked.matches("scope=\"row\"").count(), 2, "{clicked}");

    let plain = render(|table| table.column(TextColumn::make("name"))).await;
    assert!(!plain.contains("scope=\"row\""), "{plain}");
}

/// 同一张表里不同的行进不同的页面（能编辑的进表单，只读的进详情），占位按行取形状。
#[tokio::test]
async fn a_record_skeleton_can_differ_per_row() {
    let html = render(|table| {
        table
            .record_url("/users/current")
            .record_skeleton(RouteSkeleton::Detail)
            .record_skeleton_by(|ctx| match ctx.get("status") {
                Some(status) if status == "open" => RouteSkeleton::Form,
                _ => RouteSkeleton::Detail,
            })
            .column(TextColumn::make("name"))
    })
    .await;
    let skeleton_of = |row: &str| {
        let at = html.find(&format!(">{row}</a>")).expect(row);
        let tag = &html[html[..at].rfind("<a ").unwrap()..at];
        tag.contains("data-kxed-skeleton=\"form\"")
    };
    assert!(skeleton_of("row 1"), "{html}");
    assert!(!skeleton_of("row 2"), "{html}");
    assert!(html.contains("data-kxed-skeleton=\"detail\""), "{html}");
}

#[tokio::test]
async fn a_record_action_sends_the_row_key_and_yields_to_a_record_url() {
    let clicked =
        render(|table| table.record_action("open").column(TextColumn::make("name"))).await;
    assert!(clicked.contains("data-kxed-row-link=\"\" data-livecell-click=\"open\""));
    assert!(clicked.contains("data-livecell-params=\"[&quot;1&quot;]\""));

    let navigated = render(|table| {
        table
            .record_action("open")
            .record_url("/users/current")
            .column(TextColumn::make("name"))
    })
    .await;
    assert!(!navigated.contains("data-livecell-click=\"open\""));
    assert!(navigated.contains("href=\"/users/current\""));
}

#[tokio::test]
async fn the_column_panel_lists_every_data_column_except_always_visible_ones() {
    let html = render(|table| {
        table
            .column(TextColumn::make("name"))
            .column(TextColumn::make("status").hidden_by_default())
            .column(TextColumn::make("code").always_visible())
    })
    .await;

    assert!(html.contains(">Code</th>"));
    assert!(!html.contains("data-livecell-value=\"array\" type=\"checkbox\" value=\"code\""));
    assert!(!html.contains("kxed-table-select"), "选择列不进列设置");

    assert!(html.contains(">Name</th>"));
    assert!(!html.contains(">Status</th>"));
    assert!(html.contains("data-livecell-field=\"$table.users.cols\""));
    assert!(html.contains("checked data-livecell-debounce=\"0\" data-livecell-events=\"change\" data-livecell-model=\"field:$table.users.cols\" data-livecell-value=\"array\" type=\"checkbox\" value=\"name\""));
    assert!(html.contains("data-livecell-value=\"array\" type=\"checkbox\" value=\"status\""));
    assert!(!html.contains("checked data-livecell-debounce=\"0\" data-livecell-events=\"change\" data-livecell-model=\"field:$table.users.cols\" data-livecell-value=\"array\" type=\"checkbox\" value=\"status\""));
}

#[tokio::test]
async fn a_searchable_column_gets_its_own_header_row_input() {
    let html = render(|table| {
        table
            .column(TextColumn::make("name").searchable())
            .column(TextColumn::make("status"))
    })
    .await;
    assert!(html.contains("data-livecell-model=\"field:$table.users.s_name\""));
    assert!(!html.contains("field:$table.users.s_status"));
    assert_eq!(html.matches("<tr class=\"kxed-table-row\">").count(), 2);
}

#[tokio::test]
async fn per_page_options_render_a_bound_select_with_the_current_value() {
    let html = render(|table| {
        table
            .per_page_options([2, 5, 500])
            .column(TextColumn::make("name"))
    })
    .await;
    assert!(!html.contains("<select"), "{html}");
    assert!(html.contains("role=\"combobox\""), "{html}");
    assert!(html.contains("role=\"listbox\""), "{html}");
    assert!(html.contains("data-livecell-model=\"field:$table.users.per_page\""));
    assert!(
        html.contains("aria-selected=\"true\" data-kxed-label=\"2 / page\" data-kxed-value=\"2\"")
    );
    assert!(
        html.contains("aria-selected=\"false\" data-kxed-label=\"5 / page\" data-kxed-value=\"5\"")
    );
    assert!(!html.contains("500 / page"), "超出上限的选项被丢弃");
    assert!(
        html.contains("<div class=\"kxed-pagination-size\"><div class=\"kxed-select-panel kxed-picker-root kxed-select-compact\" data-kxed-size=\"md\""),
        "条数下拉与独立 Pagination 同一 DOM，并与页码同取 xs 档：{html}"
    );
    assert!(html.contains("kxed-pagination-select"), "{html}");
    let pagination = html
        .split("kxed-table-pagination")
        .nth(1)
        .expect("pagination bar");
    assert!(
        pagination.contains("field:$table.users.per_page"),
        "每页条数随分页条渲染在页码之后"
    );
}

/// 列表工具栏：搜寻在起始侧，产品动作、密度与列设置在末尾侧。
#[tokio::test]
async fn the_toolbar_puts_search_first_and_settings_last() {
    let html = render(|table| {
        table
            .searchable()
            .with_density_select()
            .with_column_settings()
            .column(TextColumn::make("name"))
    })
    .await;
    let search = html
        .find("kxed-table-toolbar-search")
        .expect("search group");
    let options = html
        .find("kxed-table-toolbar-options")
        .expect("options group");
    assert!(search < options, "{html}");
    assert!(
        html[search..options]
            .contains("<span class=\"kxed-table-search-icon\" aria-hidden=\"true\"><svg"),
        "搜索框左侧带不参与读屏的放大镜：{html}"
    );
    let (_, settings) = html.split_at(options);
    assert!(
        settings.contains("data-kxed-density-select=\"users_density\""),
        "{html}"
    );
    assert!(settings.contains("field:$table.users.cols"), "{html}");
    assert!(!html[search..options].contains("data-kxed-density-select"));
}

/// 第一行起始侧有搜索时筛选排在操作之后，另占第二行；没有时排在操作之前，两者同一行。
#[tokio::test]
async fn filters_lead_the_toolbar_when_nothing_else_starts_its_first_row() {
    for searchable in [true, false] {
        let html = render(|table| {
            let table = if searchable {
                table.searchable()
            } else {
                table
            };
            table
                .with_column_settings()
                .filter_bar(FilterBar::new().basic(TextFilter::make("name").label("Name")))
                .column(TextColumn::make("name"))
        })
        .await;
        let at = |class: &str| {
            html.find(class)
                .unwrap_or_else(|| panic!("{class}: {html}"))
        };
        let (filters, options) = (
            at("class=\"kxed-table-toolbar-filters\""),
            at("class=\"kxed-table-toolbar-options\""),
        );
        assert_eq!(options < filters, searchable, "{html}");
    }
}

#[tokio::test]
async fn without_column_settings_drops_the_columns_panel() {
    let html = render(|table| {
        table
            .without_column_settings()
            .column(TextColumn::make("name"))
            .column(TextColumn::make("status").hidden_by_default())
    })
    .await;
    assert!(!html.contains("field:$table.users.cols"), "{html}");
}
