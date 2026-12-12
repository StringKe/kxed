use super::super::DashboardPage;
use super::{DashboardContract, DashboardWidget, DashboardWidgets, WidgetData};
use crate::fly::ResourceError;
use crate::hooks::{
    DashboardHook, HookAmbient, HookPayload, HookScope, RenderHookRegistration, RenderHookRegistry,
    RenderHookRuntime,
};
use crate::sdui::{
    render_to_string, Dashboard, LiveComponent, PageLanguage, RenderCtx, Schema, SchemaNode, Stat,
    StatWidget, TextInput, Viewer,
};

struct IdWidget {
    id: &'static str,
    heading: &'static str,
}

impl DashboardWidget for IdWidget {
    type Data = &'static str;
    type Widget = StatWidget;

    async fn load(&self, _viewer: &Viewer) -> Result<WidgetData<Self::Data>, ResourceError> {
        Ok(WidgetData::new("42"))
    }

    fn build(&self, value: Option<&&'static str>) -> StatWidget {
        let card = StatWidget::make()
            .widget_id(self.id)
            .heading(self.heading)
            .footer(SchemaNode::view("widget-footer-content"));
        match value {
            Some(v) => card.stat(Stat::make("Metric", *v)),
            None => card.stat(Stat::make("Metric", "0")),
        }
    }
}

struct FilteredBoard;

impl DashboardContract for FilteredBoard {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Analytics".to_string()
    }

    fn filters_schema(&self) -> Option<Schema> {
        Some(Schema::new().component(TextInput::make("$dashboard_filters.region")))
    }

    fn widgets(&self) -> DashboardWidgets {
        DashboardWidgets::new()
            .widget(IdWidget {
                id: "revenue",
                heading: "Revenue",
            })
            .widget(IdWidget {
                id: "orders",
                heading: "Orders",
            })
    }
}

struct PlainBoard;

impl DashboardContract for PlainBoard {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Plain".to_string()
    }

    fn widgets(&self) -> DashboardWidgets {
        DashboardWidgets::new().widget(IdWidget {
            id: "revenue",
            heading: "Revenue",
        })
    }
}

#[test]
fn dashboard_page_renders_filters_before_and_after_hooks() {
    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::view(
        DashboardHook::FiltersBefore,
        |ctx| {
            let id = match ctx.payload() {
                HookPayload::Dashboard { id } => id.unwrap_or("none"),
                _ => "wrong",
            };
            format!("[filters-before:{id}]")
        },
    ));
    registry.add(RenderHookRegistration::view(
        DashboardHook::FiltersAfter,
        |_| "[filters-after]",
    ));

    let page = DashboardPage::make(FilteredBoard);
    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new());
    let ctx = RenderCtx::new("analytics-dash", 1).with_hook_runtime(runtime);
    let html = render_to_string(|sink| page.render(ctx, sink));

    let before_at = html
        .find("[filters-before:analytics-dash]")
        .expect("FiltersBefore hook rendered");
    let filters_at = html
        .find("kxed-dashboard-filters")
        .expect("filter bar rendered");
    let after_at = html
        .find("[filters-after]")
        .expect("FiltersAfter hook rendered");
    let widgets_at = html
        .find("kxed-resource-dashboard")
        .expect("dashboard widget grid rendered");

    assert!(
        before_at < filters_at && filters_at < after_at && after_at < widgets_at,
        "unexpected ordering: {html}"
    );
}

#[test]
fn dashboard_page_without_filters_schema_still_renders_filter_hooks_when_registered() {
    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::view(
        DashboardHook::FiltersBefore,
        |_| "[plain-filters-before]",
    ));
    registry.add(RenderHookRegistration::view(
        DashboardHook::FiltersAfter,
        |_| "[plain-filters-after]",
    ));

    let page = DashboardPage::make(PlainBoard);
    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new());
    let ctx = RenderCtx::new("plain-dash", 1).with_hook_runtime(runtime);
    let html = render_to_string(|sink| page.render(ctx, sink));

    let before_at = html
        .find("[plain-filters-before]")
        .expect("FiltersBefore rendered");
    let after_at = html
        .find("[plain-filters-after]")
        .expect("FiltersAfter rendered");
    let widgets_at = html
        .find("kxed-resource-dashboard")
        .expect("dashboard rendered");
    assert!(before_at < after_at && after_at < widgets_at, "{html}");
}

#[test]
fn dashboard_renders_header_and_footer_widget_hooks_in_exact_positions() {
    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::view(
        DashboardHook::HeaderWidgetsBefore,
        |ctx| {
            let id = match ctx.payload() {
                HookPayload::Dashboard { id } => id.unwrap_or("none"),
                _ => "wrong",
            };
            format!("[hdr-before:{id}]")
        },
    ));
    registry.add(RenderHookRegistration::view(
        DashboardHook::HeaderWidgetsAfter,
        |_| "[hdr-after]",
    ));
    registry.add(RenderHookRegistration::view(
        DashboardHook::FooterWidgetsBefore,
        |_| "[ftr-before]",
    ));
    registry.add(RenderHookRegistration::view(
        DashboardHook::FooterWidgetsAfter,
        |_| "[ftr-after]",
    ));

    let dashboard = Dashboard::make("Overview")
        .id("exec-board")
        .header_widget(
            StatWidget::make()
                .heading("HeaderStat")
                .stat(Stat::make("A", "1")),
        )
        .widget(
            StatWidget::make()
                .heading("BodyStat")
                .stat(Stat::make("B", "2")),
        )
        .footer_widget(
            StatWidget::make()
                .heading("FooterStat")
                .stat(Stat::make("C", "3")),
        );

    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new());
    let ctx = RenderCtx::new("dashboard", 1).with_hook_runtime(runtime);
    let html = render_to_string(|sink| dashboard.render(ctx, sink));

    let hdr_before = html
        .find("[hdr-before:exec-board]")
        .expect("HeaderWidgetsBefore");
    let hdr_sec = html.find("HeaderStat").expect("header widget");
    let hdr_after = html.find("[hdr-after]").expect("HeaderWidgetsAfter");
    let body_sec = html.find("BodyStat").expect("body widget");
    let ftr_before = html.find("[ftr-before]").expect("FooterWidgetsBefore");
    let ftr_sec = html.find("FooterStat").expect("footer widget");
    let ftr_after = html.find("[ftr-after]").expect("FooterWidgetsAfter");

    assert!(
        hdr_before < hdr_sec
            && hdr_sec < hdr_after
            && hdr_after < body_sec
            && body_sec < ftr_before
            && ftr_before < ftr_sec
            && ftr_sec < ftr_after,
        "unexpected ordering: {html}"
    );
}

#[test]
fn widget_chrome_hooks_respect_widget_scope_and_exact_dom_placement() {
    let mut registry = RenderHookRegistry::new();
    registry.add(
        RenderHookRegistration::view(DashboardHook::WidgetBodyBefore, |ctx| {
            let kind = match ctx.payload() {
                HookPayload::Widget { kind } => kind,
                _ => "wrong",
            };
            format!(
                "[body-before:{}:{kind}]",
                ctx.ambient().widget_id.unwrap_or("none")
            )
        })
        .scope(HookScope::widget("revenue")),
    );
    registry.add(
        RenderHookRegistration::view(DashboardHook::WidgetFooterAfter, |ctx| {
            format!(
                "[footer-after:{}]",
                ctx.ambient().widget_id.unwrap_or("none")
            )
        })
        .scope(HookScope::widget("orders")),
    );

    let dashboard = Dashboard::make("Overview")
        .widget(
            StatWidget::make()
                .widget_id("revenue")
                .heading("Revenue")
                .footer(SchemaNode::view("rev-footer"))
                .stat(Stat::make("MRR", "$100")),
        )
        .widget(
            StatWidget::make()
                .widget_id("orders")
                .heading("Orders")
                .footer(SchemaNode::view("ord-footer"))
                .stat(Stat::make("Count", "25")),
        );

    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new());
    let ctx = RenderCtx::new("dashboard", 1).with_hook_runtime(runtime);
    let html = render_to_string(|sink| dashboard.render(ctx, sink));

    // Scoped WidgetBodyBefore hits only "revenue", inside .kxed-widget-body before stat content.
    assert_eq!(
        html.matches("[body-before:revenue:widget]").count(),
        1,
        "{html}"
    );
    assert!(!html.contains("[body-before:orders"), "{html}");
    let rev_body_open = html.find("kxed-widget-body").unwrap();
    let rev_hook = html.find("[body-before:revenue:widget]").unwrap();
    let rev_stat = html.find("MRR").unwrap();
    assert!(rev_body_open < rev_hook && rev_hook < rev_stat, "{html}");

    // Scoped WidgetFooterAfter hits only "orders", after .kxed-widget-footer and before </section>.
    assert_eq!(html.matches("[footer-after:orders]").count(), 1, "{html}");
    assert!(!html.contains("[footer-after:revenue]"), "{html}");
    let ord_footer = html.find("ord-footer").unwrap();
    let ord_after = html.find("[footer-after:orders]").unwrap();
    let ord_close = html[ord_after..].find("</section>").unwrap() + ord_after;
    assert!(ord_footer < ord_after && ord_after < ord_close, "{html}");
}

#[test]
fn dashboard_and_widget_produce_identical_dom_with_no_hooks() {
    let page = DashboardPage::make(FilteredBoard);
    let plain_ctx = RenderCtx::new("analytics", 1);
    let empty_registry = RenderHookRegistry::new();
    let empty_rt = RenderHookRuntime::new(&empty_registry, HookAmbient::new());
    let hook_ctx = RenderCtx::new("analytics", 1).with_hook_runtime(empty_rt);

    assert_eq!(
        render_to_string(|sink| page.render(plain_ctx, sink)),
        render_to_string(|sink| page.render(hook_ctx, sink))
    );

    let dashboard = Dashboard::make("Overview")
        .header_widget(
            StatWidget::make()
                .widget_id("h1")
                .heading("H")
                .stat(Stat::make("A", "1")),
        )
        .widget(
            StatWidget::make()
                .widget_id("b1")
                .heading("B")
                .stat(Stat::make("B", "2")),
        )
        .footer_widget(
            StatWidget::make()
                .widget_id("f1")
                .heading("F")
                .stat(Stat::make("C", "3")),
        );

    assert_eq!(
        render_to_string(|sink| dashboard.render(plain_ctx, sink)),
        render_to_string(|sink| dashboard.render(hook_ctx, sink))
    );
}
