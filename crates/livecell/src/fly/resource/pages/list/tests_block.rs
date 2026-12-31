//! 列表页的排列顺序：页签在容器外，搜索与筛选在标题带第二行；声明了筛选在部件之上时筛选行移到部件之前。

use super::ListPage;
use super::tests_summary_scope::SummaryScopeRes;
use crate::fly::resource::ResourceContract;
use crate::sdui::{LivecellRuntime, Stat, Viewer, Widgets, icons};
use serde_json::{Value, json};

/// 每个片段恰好出现一次，并按给出的顺序排列。
fn assert_order(html: &str, needles: &[&str]) {
    let found: Vec<usize> = needles
        .iter()
        .map(|needle| {
            assert_eq!(html.matches(needle).count(), 1, "{needle}: {html}");
            html.find(needle).expect(needle)
        })
        .collect();
    assert!(found.is_sorted(), "{needles:?}: {html}");
}

#[tokio::test]
async fn filters_stay_in_the_block_below_the_widgets() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/orders", move || {
            ListPage::make(SummaryScopeRes::new())
                .table_heading("Order lines")
                .header_summary(|_, _, _| async { Ok(vec![Stat::make("Scope", "all")]) })
        })
        .expect("register page");
    let page = runtime
        .test("/orders", Viewer::anonymous())
        .await
        .expect("mount");
    assert_order(
        page.html(),
        &[
            "class=\"kxed-table-tabs\"",
            "data-kxed-header-widgets=\"true\"",
            "class=\"kxed-table-block\"",
            "class=\"kxed-table-heading\"",
            "class=\"kxed-table-toolbar-filters\"",
            "class=\"kxed-table-search\"",
            "class=\"kxed-bar-filter\"",
            "class=\"kxed-table-panel\"",
        ],
    );
}

#[tokio::test]
async fn filters_above_widgets_moves_the_filter_row_out_of_the_block() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/orders", move || {
            ListPage::make(SummaryScopeRes::new())
                .table_heading("Order lines")
                .filters_above_widgets()
                .header_summary(|_, _, query| {
                    let region = query.filter("region").cloned().unwrap_or(Value::Null);
                    async move {
                        // 这个市场没有数据：部件为空，筛选仍留在原处。
                        if region == "eu" {
                            return Ok(Vec::new());
                        }
                        Ok(vec![Stat::make("Scope", format!("in-{region}"))])
                    }
                })
        })
        .expect("register page");
    let mut page = runtime
        .test("/orders", Viewer::anonymous())
        .await
        .expect("mount");
    page.assert_see("in-null");
    page.set("field:$table.orders.f_region", json!("us"))
        .sync()
        .await
        .expect("filter");
    page.assert_see("in-\"us\"");
    assert_order(
        page.html(),
        &[
            "class=\"kxed-table-tabs\"",
            "class=\"kxed-bar-filter\"",
            "class=\"kxed-filter-chips\"",
            "data-kxed-header-widgets=\"true\"",
            "class=\"kxed-table-block\"",
            "class=\"kxed-table-heading\"",
            "class=\"kxed-table-search\"",
            "class=\"kxed-table-panel\"",
            "class=\"kxed-table-scroll\"",
        ],
    );

    page.set("field:$table.orders.f_region", json!("eu"))
        .sync()
        .await
        .expect("filter");
    assert!(!page.html().contains("data-kxed-header-widgets"));
    assert_order(
        page.html(),
        &[
            "class=\"kxed-table-tabs\"",
            "class=\"kxed-bar-filter\"",
            "class=\"kxed-table-block\"",
        ],
    );
}

#[tokio::test]
async fn page_copy_follows_the_widgets_result_and_the_heading_takes_a_badge() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/orders", move || {
            ListPage::make(SummaryScopeRes::new())
                .subheading("static line")
                .table_heading_badge("Last 30 days")
                .header_widgets(|_, _, query| {
                    let region = query
                        .filter("region")
                        .and_then(Value::as_str)
                        .unwrap_or("all")
                        .to_owned();
                    Box::pin(async move {
                        // 只给页头说明、没有部件。
                        let widgets = Widgets::make().page_help(format!("help-{region}"));
                        Ok(if region == "eu" {
                            widgets.page_subheading("as of eu")
                        } else {
                            widgets
                        })
                    })
                })
        })
        .expect("register page");
    let mut page = runtime
        .test("/orders", Viewer::anonymous())
        .await
        .expect("mount");
    page.assert_see("help-all");
    page.assert_see("static line");
    page.assert_see("kxed-field-tooltip");
    assert!(
        crate::fly::strip_kx_anchors(page.html())
            .contains("data-variant=\"light\">Last 30 days</span></h2>"),
        "{}",
        page.html()
    );
    assert!(!page.html().contains("data-kxed-header-widgets"));

    page.set("field:$table.orders.f_region", json!("eu"))
        .sync()
        .await
        .expect("filter");
    page.assert_see("help-eu");
    page.assert_see("as of eu");
    assert!(!page.html().contains("static line"));
}

#[tokio::test]
async fn a_list_without_widgets_puts_filters_in_the_block_and_tabs_above_it() {
    let mount = |heading: Option<&'static str>| async move {
        let runtime = LivecellRuntime::default();
        runtime
            .page("/orders", move || {
                let page = ListPage::make(SummaryScopeRes::new());
                match heading {
                    Some(heading) => page
                        .table_heading(heading)
                        .table_heading_badge("Last 30 days")
                        .table_heading_icon(icons::send()),
                    None => page,
                }
            })
            .expect("register page");
        let page = runtime
            .test("/orders?orders_f_region=us", Viewer::anonymous())
            .await
            .expect("mount");
        page.html().to_owned()
    };

    let titled = mount(Some("Order lines")).await;
    assert_order(
        &titled,
        &[
            "class=\"kxed-table-tabs\"",
            "class=\"kxed-table-block\"",
            "class=\"kxed-table-heading\"",
            "class=\"kxed-table-search\"",
            "class=\"kxed-bar-filter\"",
            "class=\"kxed-filter-chips\"",
            "class=\"kxed-table-panel\"",
            "class=\"kxed-table-scroll\"",
            "kxed-table-pagination",
        ],
    );
    assert_eq!(
        titled.matches("aria-label=\"Order lines\"").count(),
        2,
        "滚动区与表格都用标题作可访问名称：{titled}"
    );
    assert!(
        crate::fly::strip_kx_anchors(&titled)
            .contains("</table></div></div><nav class=\"kxed-pagination kxed-table-pagination\""),
        "分页条紧跟在白面板后面，不在面板里：{titled}"
    );

    // 没有部件的列表页同样带上标题图标与标签。
    let heading = format!(
        "aria-hidden=\"true\">{}</span>Order lines<span class=\"kxed-badge kxed-color-gray\" data-variant=\"light\">Last 30 days</span></h2>",
        icons::send().0
    );
    assert!(
        crate::fly::strip_kx_anchors(&titled).contains(&heading),
        "{titled}"
    );

    let default = crate::fly::strip_kx_anchors(&mount(None).await);
    let expected = format!(
        "<h2 class=\"kxed-table-heading\"><span class=\"kxed-table-heading-icon\" aria-hidden=\"true\">{}</span>All {}</h2>",
        icons::table().0,
        SummaryScopeRes::plural_label()
    );
    assert!(
        default.contains(&expected),
        "没有声明时标题是表格图标、「全部」加资源名：{default}"
    );

    let hidden = mount(Some("")).await;
    assert!(!hidden.contains("kxed-table-heading"), "{hidden}");
    assert!(hidden.contains("class=\"kxed-table-search\""), "{hidden}");
}
