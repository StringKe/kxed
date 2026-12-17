use super::{settled, Open, Panel};
use crate::fly::dashboard::{
    DashboardContract, DashboardFilters, DashboardWidget, DashboardWidgets, PageSchema,
    TableWidget, TableWidgetColumn, WidgetData, ACTION_FILTER_APPLY, ACTION_FILTER_RESET,
};
use crate::fly::ResourceError;
use crate::sdui::panel::{HelpAction, HelpCallout, HelpVideo};
use crate::sdui::{
    Alert, ChartKind, ChartSeries, ChartWidget, LivecellRuntime, PageLanguage, Schema, Stat,
    StatWidget, Tab, Tabs, TextInput, Viewer,
};
use serde::Serialize;
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

#[derive(Clone)]
struct FilteredMetric {
    loads: Arc<AtomicUsize>,
}

impl DashboardWidget for FilteredMetric {
    type Data = String;
    type Widget = StatWidget;

    async fn load(&self, _viewer: &Viewer) -> Result<WidgetData<String>, ResourceError> {
        Ok(WidgetData::new("none".to_owned()))
    }

    async fn load_with_filters(
        &self,
        _viewer: &Viewer,
        filters: &DashboardFilters,
    ) -> Result<WidgetData<String>, ResourceError> {
        self.loads.fetch_add(1, Ordering::SeqCst);
        let tenant = filters.tenant().unwrap_or("all");
        let (start, end) = filters.date_range("start_date", "end_date");
        Ok(WidgetData::new(format!(
            "{tenant}:{}..{}",
            start.unwrap_or("*"),
            end.unwrap_or("*"),
        )))
    }

    fn build(&self, data: Option<&String>) -> StatWidget {
        let card = StatWidget::make().heading("Filtered Scope");
        match data {
            Some(text) => card.stat(Stat::make("Scope", text.clone())),
            None => card,
        }
    }
}

struct FilteredDashboard {
    metric: FilteredMetric,
    table_loads: Arc<AtomicUsize>,
}

impl DashboardContract for FilteredDashboard {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Analytics".to_owned()
    }

    fn help_action(&self, _page: &impl PageLanguage) -> Option<HelpAction> {
        Some(
            HelpAction::make("Analytics Help")
                .callout(HelpCallout::make("Freshness", "Updated every 5 minutes."))
                .video(HelpVideo::make(
                    "Intro",
                    "https://cdn.example.com/intro.mp4",
                )),
        )
    }

    fn filters_schema(&self) -> Option<Schema> {
        Some(
            Schema::new()
                .component(TextInput::make("$dashboard_filters.tenant").label("Tenant"))
                .component(TextInput::make("$dashboard_filters.start_date").label("Start"))
                .component(TextInput::make("$dashboard_filters.end_date").label("End")),
        )
    }

    fn default_filters(&self) -> DashboardFilters {
        DashboardFilters::new()
            .with("tenant", "acme")
            .with("start_date", "2026-01-01")
            .with("end_date", "2026-01-31")
    }

    fn widgets(&self) -> DashboardWidgets {
        let table_loads = self.table_loads.clone();
        let table = TableWidget::make("Top Regions")
            .column("region", "Region")
            .column_with(
                TableWidgetColumn::make("revenue", "Revenue")
                    .align_right()
                    .format(|v| format!("${}", v.as_i64().unwrap_or(0))),
            )
            .load_with_filters(move |_viewer, filters| {
                let loads = table_loads.clone();
                async move {
                    loads.fetch_add(1, Ordering::SeqCst);
                    let tenant = filters.tenant().unwrap_or("all");
                    Ok(WidgetData::new(vec![json!({
                        "region": format!("{tenant}-US"),
                        "revenue": 4200
                    })]))
                }
            });
        DashboardWidgets::new()
            .widget(self.metric.clone())
            .widget(table)
    }
}

#[tokio::test]
async fn dashboard_global_filters_refresh_all_widgets_including_table_widget() {
    let runtime = LivecellRuntime::default();
    let metric_loads = Arc::new(AtomicUsize::new(0));
    let table_loads = Arc::new(AtomicUsize::new(0));
    let metric = FilteredMetric {
        loads: metric_loads.clone(),
    };
    let table_loads_clone = table_loads.clone();

    Panel::new("admin", "/admin", Arc::new(Open(AtomicBool::new(true))))
        .dashboard("/analytics", move || FilteredDashboard {
            metric: metric.clone(),
            table_loads: table_loads_clone.clone(),
        })
        .register(&runtime)
        .expect("register analytics dashboard");

    let mut page = runtime
        .test("/admin/analytics", Viewer::authenticated("alice"))
        .await
        .expect("mount analytics");
    let html = settled(&mut page).await;

    assert!(
        html.contains("data-kxed-dashboard-filters=\"true\""),
        "{html}"
    );
    assert!(html.contains("Analytics Help"), "{html}");
    assert!(html.contains("acme:2026-01-01..2026-01-31"), "{html}");
    assert!(html.contains("acme-US"), "{html}");
    assert!(html.contains("$4200"), "{html}");
    assert!(
        html.contains("--kxed-widget-span:12"),
        "TableWidget should default to full-width span: {html}"
    );

    // 变更全局筛选：并发刷新全部卡片（StatWidget 与 TableWidget）。
    page.call(
        ACTION_FILTER_APPLY,
        vec![json!({
            "tenant": "globex",
            "start_date": "2026-02-01",
            "end_date": "2026-02-28"
        })],
    )
    .await
    .expect("apply dashboard filters");

    let after = page.html().to_owned();
    assert!(after.contains("globex:2026-02-01..2026-02-28"), "{after}");
    assert!(after.contains("globex-US"), "{after}");
    assert!(metric_loads.load(Ordering::SeqCst) >= 2);
    assert!(table_loads.load(Ordering::SeqCst) >= 2);

    // 重置筛选恢复默认值。
    page.call(ACTION_FILTER_RESET, vec![])
        .await
        .expect("reset dashboard filters");
    assert!(page.html().contains("acme:2026-01-01..2026-01-31"));
}

struct AsyncFilterDashboard;

impl DashboardContract for AsyncFilterDashboard {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Report".to_owned()
    }

    fn filters_schema(&self) -> Option<Schema> {
        Some(Schema::new().component(
            crate::sdui::Select::make("$dashboard_filters.target").options_async(|_| async {
                Ok(vec![crate::sdui::SelectOption::new("t1", "Target One")])
            }),
        ))
    }

    fn widgets(&self) -> DashboardWidgets {
        DashboardWidgets::new()
    }
}

#[tokio::test]
async fn dashboard_filter_select_options_async_are_loaded_on_mount() {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(Open(AtomicBool::new(true))))
        .dashboard("/report", || AsyncFilterDashboard)
        .register(&runtime)
        .expect("register report dashboard");
    let mut page = runtime
        .test("/admin/report", Viewer::authenticated("alice"))
        .await
        .expect("mount report");
    let html = settled(&mut page).await;
    assert!(html.contains("Target One"), "{html}");
}

#[derive(Serialize)]
struct RegionRow {
    region: &'static str,
    orders: u32,
}

#[tokio::test]
async fn page_schema_composes_stat_chart_table_form_tabs_alert_without_boilerplate() {
    let runtime = LivecellRuntime::default();
    let submitted = Arc::new(AtomicUsize::new(0));
    let submitted_clone = submitted.clone();

    Panel::new("admin", "/admin", Arc::new(Open(AtomicBool::new(true))))
        .page_schema("/workbench", "Workbench", move || {
            let submitted = submitted_clone.clone();
            PageSchema::make("Operations Workbench")
                .subheading("All-in-one declarative grid page")
                .help_action(
                    HelpAction::make("Workbench Guide")
                        .callout(HelpCallout::make("Quickstart", "Combine any blocks.")),
                )
                .alert(Alert::info("Maintenance window scheduled at 02:00 UTC."))
                .stat(Stat::number("Active Users", 1280.0))
                .span(4)
                .chart(
                    ChartWidget::make(ChartKind::Line)
                        .heading("Hourly Throughput")
                        .labels(["00:00", "01:00"])
                        .series(ChartSeries::new("RPS", [120.0, 185.0])),
                )
                .span(8)
                .table(
                    TableWidget::make("Region Breakdown")
                        .column("region", "Region")
                        .column("orders", "Orders")
                        .records([
                            RegionRow {
                                region: "APAC",
                                orders: 640,
                            },
                            RegionRow {
                                region: "EMEA",
                                orders: 410,
                            },
                        ]),
                )
                .form_with_action(
                    Schema::new().component(TextInput::make("note").label("Shift Note")),
                    "Save Note",
                    "save_note",
                )
                .tabs(Tabs::make("sections").tabs([
                    Tab::make("Overview").schema(Schema::new()),
                    Tab::make("History").schema(Schema::new()),
                ]))
                .on_event(move |event, _store| {
                    let submitted = submitted.clone();
                    async move {
                        if event.target == "save_note" {
                            submitted.fetch_add(1, Ordering::SeqCst);
                        }
                        Ok(())
                    }
                })
        })
        .register(&runtime)
        .expect("register page_schema");

    let mut page = runtime
        .test("/admin/workbench", Viewer::authenticated("alice"))
        .await
        .expect("mount workbench");

    let html = page.html().to_owned();
    assert!(html.contains("data-kxed-page-schema=\"true\""), "{html}");
    assert!(html.contains("Operations Workbench"), "{html}");
    assert!(html.contains("Workbench Guide"), "{html}");
    assert!(html.contains("Maintenance window scheduled"), "{html}");
    assert!(html.contains("Active Users"), "{html}");
    assert!(html.contains("Hourly Throughput"), "{html}");
    assert!(html.contains("APAC"), "{html}");
    assert!(html.contains("EMEA"), "{html}");
    assert!(html.contains("Save Note"), "{html}");
    assert!(html.contains("Overview"), "{html}");

    page.call("save_note", vec![])
        .await
        .expect("trigger page_schema event");
    assert_eq!(submitted.load(Ordering::SeqCst), 1);
}
