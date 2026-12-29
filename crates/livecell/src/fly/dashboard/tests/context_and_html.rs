use super::*;
use crate::fly::dashboard::{
    ACTION_FILTER_APPLY, ACTION_REFRESH, DashboardFilters, DashboardLoadCtx, TableWidget,
    TableWidgetColumn,
};
use crate::sdui::Link;
use serde_json::json;

#[derive(Clone)]
struct SharedMetrics {
    revenue: f64,
    orders: u64,
}

#[derive(Clone)]
struct ContextStatWidget {
    heading: &'static str,
    pick: fn(&SharedMetrics) -> f64,
}

impl DashboardWidget for ContextStatWidget {
    type Data = f64;
    type Widget = StatWidget;

    async fn load(&self, _viewer: &Viewer) -> Result<WidgetData<f64>, ResourceError> {
        Ok(WidgetData::new(0.0))
    }

    async fn load_with_context(
        &self,
        _viewer: &Viewer,
        _filters: &DashboardFilters,
        context: &DashboardLoadCtx,
    ) -> Result<WidgetData<f64>, ResourceError> {
        let metrics = context
            .get::<SharedMetrics>()
            .ok_or_else(|| ResourceError::failed("missing shared context"))?;
        Ok(WidgetData::new((self.pick)(metrics)))
    }

    fn build(&self, total: Option<&f64>) -> StatWidget {
        let card = StatWidget::make().heading(self.heading);
        match total {
            Some(total) => card.stat(Stat::number("Value", *total)),
            None => card,
        }
    }
}

#[derive(Clone)]
struct SharedContextBoard {
    context_loads: Arc<AtomicUsize>,
    fail_context: Arc<AtomicBool>,
}

impl DashboardContract for SharedContextBoard {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Shared".to_owned()
    }

    fn refresh_label(_page: &impl PageLanguage) -> Option<String> {
        Some("Refresh".to_owned())
    }

    fn header_links(&self, filters: &DashboardFilters, context: &DashboardLoadCtx) -> Vec<Link> {
        let day = filters.get_str("day").unwrap_or("all");
        context
            .get::<SharedMetrics>()
            .map(|metrics| {
                let url = format!("/export?day={day}&orders={}", metrics.orders);
                Link::make("Export CSV", url).external()
            })
            .into_iter()
            .collect()
    }

    async fn load_context(
        &self,
        _viewer: &Viewer,
        _filters: &DashboardFilters,
    ) -> Result<DashboardLoadCtx, ResourceError> {
        self.context_loads.fetch_add(1, Ordering::SeqCst);
        if self.fail_context.load(Ordering::SeqCst) {
            return Err(ResourceError::failed("shared backend down"));
        }
        Ok(DashboardLoadCtx::new(SharedMetrics {
            revenue: 420.0,
            orders: 19,
        }))
    }

    fn widgets(&self) -> DashboardWidgets {
        let table = TableWidget::make("Summary")
            .column_with(
                TableWidgetColumn::make("status", "Status").format_html(|val, sink| {
                    let text = val.as_str().unwrap_or("");
                    sink.render(kxed_view::view! {
                        <span class="kxed-badge">{text}</span>
                    });
                }),
            )
            .column_with(TableWidgetColumn::make("orders", "Orders").render_row_html(
                |row, _locale, sink| {
                    let count = row.get("orders").and_then(|v| v.as_u64()).unwrap_or(0);
                    let label = format!("{count} items");
                    sink.render(kxed_view::view! {
                        <span class="kxed-count">{&label}</span>
                    });
                },
            ))
            .load_with_context(|_viewer, _filters, ctx| async move {
                let metrics = ctx
                    .get::<SharedMetrics>()
                    .ok_or_else(|| ResourceError::failed("missing table context"))?;
                Ok(WidgetData::new(vec![json!({
                    "status": "<script>alert(1)</script>",
                    "orders": metrics.orders,
                })]))
            });

        DashboardWidgets::new()
            .widget(ContextStatWidget {
                heading: "Revenue",
                pick: |m| m.revenue,
            })
            .widget(ContextStatWidget {
                heading: "Orders",
                pick: |m| m.orders as f64,
            })
            .widget(table)
    }
}

#[test]
fn a_table_widget_with_a_record_url_marks_the_first_cell_as_the_row_header() {
    use crate::sdui::{ClosureCtx, RenderOperation, Widget, cell_text, render_to_string};

    let (errors, state, viewer) = (Default::default(), json!({}), Viewer::anonymous());
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let render = |table: TableWidget| {
        crate::fly::strip_kx_anchors(&render_to_string(|sink| table.body(&ctx, sink)))
    };
    let table = || {
        TableWidget::make("Summary")
            .column("name", "Name")
            .column("orders", "Orders")
            .rows([json!({"id": 7, "name": "A", "orders": 1})])
    };

    let linked = render(
        table().record_url(|ctx: &ClosureCtx<'_>| format!("/s/{}", cell_text(ctx.get("id")))),
    );
    assert_eq!(linked.matches("scope=\"row\"").count(), 1, "{linked}");
    assert!(linked.contains("href=\"/s/7\">A</a></th>"), "{linked}");

    let plain = render(table());
    assert!(!plain.contains("scope=\"row\""), "{plain}");

    let titled = render(
        table()
            .column_with(TableWidgetColumn::make("id", "ID").record_title())
            .record_url("/s/7"),
    );
    assert_eq!(titled.matches("scope=\"row\"").count(), 1, "{titled}");
    assert!(titled.contains("href=\"/s/7\">7</a></th>"), "{titled}");
    assert!(titled.contains(">A</td>"), "{titled}");
}

#[tokio::test]
async fn dashboard_load_ctx_runs_once_per_round_and_renders_safe_html_cells() {
    let context_loads = Arc::new(AtomicUsize::new(0));
    let fail_context = Arc::new(AtomicBool::new(false));
    let board = SharedContextBoard {
        context_loads: Arc::clone(&context_loads),
        fail_context: Arc::clone(&fail_context),
    };
    let runtime = runtime_with(move || board.clone(), open());
    let mut page = runtime
        .test("/admin", Viewer::authenticated("alice"))
        .await
        .unwrap();
    let html = settled(&mut page).await;

    assert_eq!(
        context_loads.load(Ordering::SeqCst),
        1,
        "initial mount with 3 widgets (including TableWidget) must call load_context exactly once"
    );
    assert!(html.contains("420"), "revenue widget rendered: {html}");
    assert!(html.contains("19 items"), "row html cell rendered: {html}");
    assert!(html.contains("kxed-badge"), "html badge rendered: {html}");
    assert!(
        !html.contains("<script>alert(1)</script>"),
        "Html::text inside format_html must escape XSS payload: {html}"
    );
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));

    page.call(ACTION_REFRESH, vec![]).await.unwrap();
    assert_eq!(
        context_loads.load(Ordering::SeqCst),
        2,
        "refresh must invoke load_context once more for the entire round"
    );
}

#[tokio::test]
async fn header_links_follow_the_filters_and_leave_when_the_context_fails() {
    let fail_context = Arc::new(AtomicBool::new(false));
    let board = SharedContextBoard {
        context_loads: Arc::default(),
        fail_context: Arc::clone(&fail_context),
    };
    let runtime = runtime_with(move || board.clone(), open());
    let mut page = runtime
        .test("/admin", Viewer::authenticated("alice"))
        .await
        .unwrap();
    page.assert_dont_see("href=\"/export");

    let html = settled(&mut page).await;
    assert!(
        html.contains("href=\"/export?day=all&amp;orders=19\""),
        "{html}"
    );
    let link = html.find("href=\"/export").unwrap();
    assert!(link < html.find(ACTION_REFRESH).unwrap(), "{html}");

    page.call(ACTION_FILTER_APPLY, [json!({ "day": "today" })])
        .await
        .unwrap();
    page.assert_see("href=\"/export?day=today&amp;orders=19\"");

    fail_context.store(true, Ordering::SeqCst);
    page.call(ACTION_REFRESH, []).await.unwrap();
    page.assert_dont_see("href=\"/export");
}

#[tokio::test]
async fn dashboard_default_refresh_label_and_closure_widget_builders() {
    use super::{open, opened, runtime_with};
    use crate::fly::ResourceError;
    use crate::fly::dashboard::{ACTION_REFRESH, DashboardContract, DashboardWidgets, WidgetData};
    use crate::sdui::{Language, Locale, PageLanguage, Stat, StatWidget, Viewer};

    struct QuickBoard;

    impl DashboardContract for QuickBoard {
        fn localized_label(_page: &impl PageLanguage) -> String {
            "Quick Overview".to_owned()
        }

        fn widgets(&self) -> DashboardWidgets {
            DashboardWidgets::new()
                .stat_fn("今日订单", |_viewer: Viewer| async {
                    Ok(WidgetData::new(42usize))
                })
                .widget_fn(
                    |_viewer: Viewer| async { Ok(WidgetData::new("99.9%".to_owned())) },
                    |rate: Option<&String>| {
                        let card = StatWidget::make().heading("可用率");
                        match rate {
                            Some(rate) => card.stat(Stat::make("SLA", rate.clone())),
                            None => card,
                        }
                    },
                )
                .stat_fn("失败卡片", |_viewer: Viewer| async {
                    Err::<WidgetData<u64>, _>(ResourceError::failed("boom"))
                })
        }
    }

    let zh = Language::new(Locale::parse("zh-CN").unwrap(), None);
    let en = Language::new(Locale::parse("en").unwrap(), None);
    assert_eq!(QuickBoard::refresh_label(&zh).as_deref(), Some("刷新"));
    assert_eq!(QuickBoard::refresh_label(&en).as_deref(), Some("Refresh"));

    let runtime = runtime_with(|| QuickBoard, open());
    let html = opened(&runtime).await;
    assert!(html.contains(ACTION_REFRESH), "{html}");
    assert!(html.contains("今日订单"), "{html}");
    assert!(html.contains(">42<"), "{html}");
    assert!(html.contains("可用率"), "{html}");
    assert!(html.contains(">99.9%<"), "{html}");
    assert!(html.contains("失败卡片"), "{html}");
    assert!(html.contains("data-state=\"error\""), "{html}");
    // 两张 `stat_fn` 单指标卡各占一列，手写的 `StatWidget` 缺省占整行。
    assert_eq!(html.matches("--kxed-widget-span:").count(), 1, "{html}");
    assert!(html.contains("--kxed-widget-span:12"), "{html}");
}
