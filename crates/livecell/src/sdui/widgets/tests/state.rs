//! 单块卡片的状态：加载、无数据、读取失败与过期各自可辨，同一组里其他卡片照常显示读数。

use crate::sdui::widgets::{
    ChartKind, ChartSeries, ChartWidget, Stat, StatWidget, Widget, WidgetChrome, WidgetStatus,
    Widgets, render_widget,
};
use crate::sdui::{ClosureCtx, Icon, RenderSink, Section, ViewState, render_to_string};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 2026-10-19 10:42 UTC。
fn reading_time() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_792_406_520)
}

/// 页脚的时刻是带机器读值的 `<time>`，标给 runtime 按查看者时区改写，服务端文本是到分钟的 UTC。
fn assert_local_time(footer: &str, lead: &str) {
    assert!(footer.contains(&format!("{lead} <time")), "{footer}");
    assert!(
        footer.contains("datetime=\"2026-10-19T10:42Z\""),
        "{footer}"
    );
    assert!(
        footer.contains("data-livecell-local-time=\"datetime\""),
        "{footer}"
    );
    assert!(
        footer.contains("title=\"2026-10-19 10:42:00 UTC+00:00\""),
        "{footer}"
    );
    assert!(footer.contains(">2026-10-19 10:42</time>"), "{footer}");
}

fn revenue() -> StatWidget {
    StatWidget::make()
        .heading("Revenue")
        .stat(Stat::make("Total", "$ 0.00"))
}

fn card<'a>(markup: &'a str, heading: &str) -> &'a str {
    let at = markup
        .find(&format!(">{heading}</h2>"))
        .expect("card heading");
    let start = markup[..at].rfind("<section").expect("card start");
    let end = at + markup[at..].find("</section>").expect("card end");
    &markup[start..end]
}

#[test]
fn each_card_states_loading_empty_and_failure_without_affecting_its_neighbours() {
    let markup = Widgets::make()
        .widget(revenue())
        .widget(
            StatWidget::make()
                .heading("Orders")
                .stat(Stat::make("Total", "12"))
                .state(ViewState::Loading),
        )
        .widget(
            ChartWidget::make(ChartKind::Line)
                .heading("Trend")
                .series(ChartSeries::new("Revenue", vec![1.0, 2.0]))
                .state(ViewState::Empty),
        )
        .widget(
            StatWidget::make()
                .heading("Refunds")
                .stat(Stat::make("Total", "3"))
                .state(ViewState::Error("Refunds are unavailable".into())),
        )
        .render_to_string();
    let markup = super::strip_kx_anchors(&markup);

    let ready = card(&markup, "Revenue");
    assert!(ready.contains("$ 0.00"), "{ready}");
    assert!(!ready.contains("data-state="), "{ready}");

    let loading = card(&markup, "Orders");
    assert!(loading.contains("data-state=\"loading\""), "{loading}");
    assert!(loading.contains("aria-busy=\"true\""), "{loading}");
    assert!(loading.contains("role=\"status\""), "{loading}");
    assert!(loading.contains(">Total<"), "{loading}");
    assert!(loading.contains("kxed-stat-skeleton"), "{loading}");
    assert!(!loading.contains(">12<"), "{loading}");

    let pending = ChartWidget::make(ChartKind::Line)
        .heading("Pending")
        .state(ViewState::Loading)
        .render_to_string();
    assert!(
        pending.contains("class=\"kxed-skeleton kxed-skeleton-active\""),
        "{pending}"
    );
    assert!(pending.contains("role=\"status\""), "{pending}");

    let empty = card(&markup, "Trend");
    assert!(empty.contains("data-state=\"empty\""), "{empty}");
    assert!(empty.contains("No data"), "{empty}");
    let (_, empty_body) = empty.split_once("kxed-widget-body").expect("widget body");
    assert!(!empty_body.contains("<svg"), "{empty}");

    let failed = card(&markup, "Refunds");
    assert!(failed.contains("data-state=\"error\""), "{failed}");
    assert!(failed.contains("role=\"alert\""), "{failed}");
    assert!(failed.contains("Refunds are unavailable"), "{failed}");
}

#[test]
fn the_header_tells_when_the_reading_was_taken_and_whether_it_is_stale() {
    let fresh = super::strip_kx_anchors(&revenue().updated_at(reading_time()).render_to_string());
    assert!(
        fresh.contains("<div class=\"kxed-widget-extra\"><span class=\"kxed-widget-updated\">"),
        "{fresh}"
    );
    assert!(!fresh.contains("kxed-widget-footer"), "{fresh}");
    assert_local_time(&fresh, "Updated");
    assert!(!fresh.contains("data-kxed-stale"), "{fresh}");

    let stale = super::strip_kx_anchors(
        &revenue()
            .updated_at(reading_time())
            .stale(true)
            .render_to_string(),
    );
    assert!(stale.contains("data-kxed-stale=\"true\""), "{stale}");
    assert_local_time(&stale, "May be out of date; updated");
    assert!(stale.contains("$ 0.00"), "{stale}");

    let unknown = super::strip_kx_anchors(&revenue().stale(true).render_to_string());
    assert!(unknown.contains(">May be out of date</span>"), "{unknown}");
    assert!(!unknown.contains("<time"), "{unknown}");

    let plain = super::strip_kx_anchors(&revenue().render_to_string());
    assert!(!plain.contains("kxed-widget-footer"), "{plain}");
}

/// 宿主页面给出的状态取代外壳的声明，被包装 widget 的标题与读数保留。
struct Hosted<W>(W, WidgetStatus);

impl<W: Widget> Widget for Hosted<W> {
    fn chrome(&self) -> &WidgetChrome {
        self.0.chrome()
    }

    fn body(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.0.body(ctx, sink);
    }

    fn status(&self, _ctx: &ClosureCtx<'_>) -> Option<WidgetStatus> {
        Some(self.1.clone())
    }
}

#[test]
fn a_hosting_page_overrides_the_declared_state_of_the_wrapped_widget() {
    let render = |status| {
        super::strip_kx_anchors(&render_to_string(|sink| {
            render_widget(&Hosted(revenue(), status), &ClosureCtx::empty(), sink)
        }))
    };
    let denied = render(WidgetStatus::new(ViewState::Forbidden));
    assert!(denied.contains("data-state=\"forbidden\""), "{denied}");
    assert!(denied.contains(">Revenue</h2>"), "{denied}");
    assert!(!denied.contains("$ 0.00"), "{denied}");

    let stale = render(
        WidgetStatus::new(ViewState::Ready)
            .with_updated_at(reading_time())
            .with_stale(true),
    );
    assert!(stale.contains("$ 0.00"), "{stale}");
    assert!(stale.contains("data-kxed-stale=\"true\""), "{stale}");
    assert_local_time(&stale, "May be out of date; updated");
}

/// 分节作为部件：各状态下都由分节画标题带（图标与右侧操作在内），外壳不重复标题。
#[test]
fn a_section_widget_keeps_the_same_title_bar_in_every_state() {
    let render = |status| {
        let trend = Section::make("Daily trend")
            .icon(Icon::Activity)
            .header_actions("View data")
            .columns_md(2)
            .child(ChartWidget::make(ChartKind::Line).heading("People"))
            .child(
                ChartWidget::make(ChartKind::Bar)
                    .heading("Amount")
                    .icon(Icon::Table),
            );
        super::strip_kx_anchors(&render_to_string(|sink| {
            render_widget(&Hosted(trend, status), &ClosureCtx::empty(), sink)
        }))
    };
    let ready = render(WidgetStatus::new(ViewState::Ready));
    assert!(
        ready.starts_with("<section class=\"kxed-widget\" style=\"--kxed-widget-span:12\""),
        "{ready}"
    );
    assert!(
        ready.contains("data-kxed-bare=\"true\"><div class=\"kxed-widget-body\"><section class=\"kxed-section\""),
        "{ready}"
    );
    assert_eq!(ready.matches(">Daily trend</h2>").count(), 1, "{ready}");
    assert!(
        ready.contains("<div class=\"kxed-section-title\"><span class=\"kxed-section-icon\" aria-hidden=\"true\"><svg"),
        "{ready}"
    );
    assert!(
        ready.contains("<div class=\"kxed-section-body kxed-grid\" style=\"--kxed-cols-md:2\"><section class=\"kxed-widget\""),
        "图表直接是分节正文的子项：{ready}"
    );
    // 分节标题带图标时图表不加默认图标，显式写的照画。
    assert!(
        ready.contains("<h2 class=\"kxed-widget-heading\">People</h2>"),
        "{ready}"
    );
    assert!(ready.contains("</span>Amount</h2>"), "{ready}");

    let stale = render(WidgetStatus::new(ViewState::Ready).with_stale(true));
    assert!(stale.contains(">May be out of date</span>"), "{stale}");
    assert_eq!(stale.matches(">Daily trend</h2>").count(), 1, "{stale}");

    let title_bar = |html: &str| {
        let start = html
            .find("<div class=\"kxed-section-title\">")
            .expect("title");
        let end = html.find("<div class=\"kxed-section-body").expect("body");
        html[start..end].to_owned()
    };
    for state in [ViewState::Loading, ViewState::Error(String::new())] {
        let shown = render(WidgetStatus::new(state));
        assert_eq!(title_bar(&shown), title_bar(&ready), "{shown}");
        assert!(shown.contains("data-kxed-bare=\"true\""), "{shown}");
        assert!(!shown.contains("kxed-widget-heading"), "{shown}");
    }
}

#[test]
fn a_failed_card_with_a_retry_action_offers_a_button_that_reloads_only_itself() {
    let render = |status| {
        super::strip_kx_anchors(&render_to_string(|sink| {
            render_widget(&Hosted(revenue(), status), &ClosureCtx::empty(), sink)
        }))
    };
    let failed = render(
        WidgetStatus::new(ViewState::Error(String::new()))
            .with_retry("reloadCard", vec![serde_json::json!(2)]),
    );
    assert!(failed.contains("role=\"alert\""), "{failed}");
    assert!(
        failed.contains("data-livecell-click=\"reloadCard\""),
        "{failed}"
    );
    assert!(failed.contains("data-livecell-params=\"[2]\""), "{failed}");
    assert!(failed.contains(">Retry<"), "{failed}");

    let denied = render(
        WidgetStatus::new(ViewState::Forbidden)
            .with_retry("reloadCard", vec![serde_json::json!(2)]),
    );
    assert!(!denied.contains("reloadCard"), "{denied}");
}
