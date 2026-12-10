use super::*;
use crate::fly::dashboard::{
    DashboardFilters, DashboardLoadCtx, TableWidget, TableWidgetColumn, ACTION_REFRESH,
};
use crate::sdui::elements::{HtmlSpan, ToHtml};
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
                TableWidgetColumn::make("status", "Status").format_html(|val| {
                    HtmlSpan::new()
                        .class("kxed-badge")
                        .child(Html::text(val.as_str().unwrap_or("")))
                        .to_html()
                }),
            )
            .column_with(TableWidgetColumn::make("orders", "Orders").render_row_html(
                |row, _locale| {
                    let count = row.get("orders").and_then(|v| v.as_u64()).unwrap_or(0);
                    HtmlSpan::new()
                        .class("kxed-count")
                        .child(Html::text(&format!("{count} items")))
                        .to_html()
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
async fn dashboard_default_refresh_label_and_closure_widget_builders() {
    use super::{open, opened, runtime_with};
    use crate::fly::dashboard::{DashboardContract, DashboardWidgets, WidgetData, ACTION_REFRESH};
    use crate::fly::ResourceError;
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
}
