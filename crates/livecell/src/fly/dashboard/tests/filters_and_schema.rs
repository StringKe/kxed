use super::{Open, Panel, settled};
use crate::fly::ResourceError;
use crate::fly::dashboard::{
    ACTION_FILTER_APPLY, ACTION_FILTER_RESET, DashboardContract, DashboardFilters, DashboardWidget,
    DashboardWidgets, TableWidget, TableWidgetColumn, WidgetData,
};
use crate::sdui::panel::{HelpAction, HelpCallout, HelpVideo};
use crate::sdui::{LivecellRuntime, PageLanguage, Schema, Stat, StatWidget, TextInput, Viewer};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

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
                .component(
                    TextInput::make("$dashboard_filters.tenant")
                        .label("Tenant")
                        .live(),
                )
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

    page.call(ACTION_FILTER_RESET, vec![])
        .await
        .expect("reset dashboard filters");
    assert!(page.html().contains("acme:2026-01-01..2026-01-31"));

    // live 字段逐个回写：不点「筛选」也按新值重取。
    let before = metric_loads.load(Ordering::SeqCst);
    page.set("field:$dashboard_filters.tenant", "initech")
        .sync()
        .await
        .expect("write back a live filter field");
    assert_eq!(metric_loads.load(Ordering::SeqCst), before + 1);
    let written = page.html().to_owned();
    assert!(
        written.contains("initech:2026-01-01..2026-01-31"),
        "{written}"
    );
    assert!(written.contains("initech-US"), "{written}");

    // 非 live 字段随「筛选」一起送达：整批只取一轮。
    page.set("field:$dashboard_filters.start_date", "2026-03-01")
        .set("field:$dashboard_filters.end_date", "2026-03-31")
        .call(ACTION_FILTER_APPLY, vec![])
        .await
        .expect("apply with written back fields");
    assert_eq!(metric_loads.load(Ordering::SeqCst), before + 2);
    let applied = page.html().to_owned();
    assert!(
        applied.contains("initech:2026-03-01..2026-03-31"),
        "{applied}"
    );
}

struct AsyncFilterDashboard(usize);

impl DashboardContract for AsyncFilterDashboard {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Report".to_owned()
    }

    fn filters_schema(&self) -> Option<Schema> {
        let count = self.0;
        Some(Schema::new().component(
            crate::sdui::Select::make("$dashboard_filters.target").options_async(
                move |_| async move {
                    Ok((0..count)
                        .map(|i| {
                            crate::sdui::SelectOption::new(
                                format!("t{i}"),
                                format!("Target {i:02}"),
                            )
                        })
                        .collect::<Vec<_>>())
                },
            ),
        ))
    }

    fn widgets(&self) -> DashboardWidgets {
        DashboardWidgets::new()
    }
}

#[tokio::test]
async fn dashboard_filter_select_options_async_are_loaded_on_mount() {
    for count in [1, 2, 5] {
        let runtime = LivecellRuntime::default();
        Panel::new("admin", "/admin", Arc::new(Open(AtomicBool::new(true))))
            .dashboard("/report", move || AsyncFilterDashboard(count))
            .register(&runtime)
            .expect("register report dashboard");
        let mut page = runtime
            .test("/admin/report", Viewer::authenticated("alice"))
            .await
            .expect("mount report");
        let html = settled(&mut page).await;
        for i in 0..count {
            assert!(
                html.contains(&format!("Target {i:02}")),
                "missing option {i} of {count}"
            );
        }
    }
}

#[test]
fn dashboard_filter_bar_supplies_widget_styles_without_a_widget() {
    use crate::sdui::{RenderCtx, RenderSsrExt, ViewAsset};
    let ctx = RenderCtx::new("report", 0);
    for count in [0, 1, 3] {
        let mut schema = Schema::new();
        for i in 0..count {
            schema = schema.component(TextInput::make(format!("$dashboard_filters.field_{i}")));
        }
        let bar = crate::fly::dashboard::filters::render_bar(
            &schema,
            &Default::default(),
            &DashboardFilters::new(),
            &ctx,
        );
        let (html, assets) = bar.render_with_assets();
        assert!(html.contains("data-kxed-dashboard-filters=\"true\""));
        assert!(assets.items().iter().any(|asset| matches!(asset,ViewAsset::StyleSheet { href,.. } if href.ends_with("widget.css"))), "fields: {count}");
    }
}
