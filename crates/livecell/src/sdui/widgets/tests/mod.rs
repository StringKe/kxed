//! widget 合同测试：断言渲染出的 HTML 与 SVG，不断言实现细节。

mod chart;
mod display;
mod geometry;
mod stat;
mod state;

pub(crate) use crate::sdui::strip_kx_anchors;
use crate::sdui::widgets::{ChartKind, ChartWidget, Stat, StatWidget, Widget, Widgets};
use crate::sdui::{ClosureCtx, RenderSink, SchemaComponentExt, SchemaNode};

#[test]
fn grid_wraps_every_visible_card_and_writes_the_column_span() {
    let markup = strip_kx_anchors(
        &Widgets::make()
            .widget(
                StatWidget::make()
                    .heading("Revenue")
                    .description("Last 7 days")
                    .column_span(3u8)
                    .stat(Stat::make("Total", "42")),
            )
            .widget(
                ChartWidget::make(ChartKind::Line)
                    .heading("Hidden")
                    .visible(false),
            )
            .render_to_string(),
    );

    assert!(markup.contains("class=\"kxed-widgets\""));
    assert!(markup.contains("<section class=\"kxed-widget\""));
    assert!(markup.contains("style=\"--kxed-widget-span:3\""));
    assert!(markup.contains("<h2 class=\"kxed-widget-heading\">Revenue</h2>"));
    assert!(markup.contains("<p class=\"kxed-widget-description\">Last 7 days</p>"));
    assert!(markup.contains("class=\"kxed-widget-body\""));
    assert!(!markup.contains("Hidden"));
}

#[test]
fn a_single_column_card_carries_no_span_style_and_renders_its_footer() {
    let markup = strip_kx_anchors(
        &StatWidget::make()
            .column_span(1u8)
            .stat(Stat::make("Total", "1"))
            .footer(SchemaNode::view("updated just now"))
            .render_to_string(),
    );

    assert!(!markup.contains("--kxed-widget-span"));
    assert!(!markup.contains("grid-column"));
    assert!(markup.contains("<div class=\"kxed-widget-footer\">updated just now</div>"));
}

#[test]
fn stat_widget_defaults_to_full_column_span_and_allows_override() {
    let full = strip_kx_anchors(
        &StatWidget::make()
            .stat(Stat::make("Total", "42"))
            .render_to_string(),
    );
    assert!(full.contains("style=\"--kxed-widget-span:12\""), "{full}");

    let overridden = strip_kx_anchors(
        &StatWidget::make()
            .column_span(4u8)
            .stat(Stat::make("Total", "42"))
            .render_to_string(),
    );
    assert!(
        overridden.contains("style=\"--kxed-widget-span:4\""),
        "{overridden}"
    );
}

#[test]
fn widget_chrome_column_span_full_spans_all_columns() {
    let chart = strip_kx_anchors(
        &ChartWidget::make(ChartKind::Line)
            .heading("Trend")
            .column_span_full()
            .render_to_string(),
    );
    assert!(chart.contains("style=\"--kxed-widget-span:12\""), "{chart}");

    let default_chart = strip_kx_anchors(
        &ChartWidget::make(ChartKind::Line)
            .heading("Trend")
            .render_to_string(),
    );
    assert!(
        !default_chart.contains("--kxed-widget-span"),
        "{default_chart}"
    );
}

#[test]
fn the_extra_slot_sits_in_the_header_after_the_title_block() {
    let markup = strip_kx_anchors(
        &ChartWidget::make(ChartKind::Line)
            .heading("Revenue")
            .extra(SchemaNode::view("View details"))
            .render_to_string(),
    );
    let bare = strip_kx_anchors(
        &ChartWidget::make(ChartKind::Line)
            .extra(SchemaNode::view("Drill down"))
            .render_to_string(),
    );

    assert!(markup.contains("<h2 class=\"kxed-widget-heading\"><span class=\"kxed-widget-heading-icon\" aria-hidden=\"true\"><svg"));
    assert!(
        markup.contains(
            "</span>Revenue</h2><div class=\"kxed-widget-extra\">View details</div></div>"
        )
    );
    assert!(bare.contains(
        "<div class=\"kxed-widget-header\"><div class=\"kxed-widget-extra\">Drill down</div></div>"
    ));
    let described = strip_kx_anchors(
        &ChartWidget::make(ChartKind::Line)
            .heading("Revenue")
            .description("Last 7 days")
            .extra(SchemaNode::view("View details"))
            .render_to_string(),
    );
    assert!(described.contains(
        "<p class=\"kxed-widget-description\">Last 7 days</p></div><div class=\"kxed-widget-extra\">View details</div></div>"
    ));
    let plain = ChartWidget::make(ChartKind::Line).render_to_string();
    assert!(!plain.contains("kxed-widget-header"));
}

#[test]
fn headings_and_labels_are_escaped_before_they_reach_the_card() {
    let markup = StatWidget::make()
        .heading("<b>ops</b>")
        .stat(Stat::make("<i>label</i>", "<script>"))
        .render_to_string();

    assert!(markup.contains("&lt;b&gt;ops&lt;/b&gt;"));
    assert!(markup.contains("&lt;i&gt;label&lt;/i&gt;"));
    assert!(markup.contains("&lt;script&gt;"));
    assert!(!markup.contains("<script>"));
}

#[test]
fn widgets_mix_boxed_widgets_and_report_their_count() {
    let widgets = Widgets::make()
        .boxed(Box::new(StatWidget::make().stat(Stat::make("A", "1"))))
        .widget(ChartWidget::make(ChartKind::Bar).heading("B"))
        .widgets(vec![
            StatWidget::make().stat(Stat::make("C", "3")),
            StatWidget::make().stat(Stat::make("D", "4")),
        ]);

    assert_eq!(widgets.len(), 4);
    assert!(!widgets.is_empty());
    let markup = widgets.render_schema_to_string(&ClosureCtx::empty());
    assert_eq!(markup.matches("<section class=\"kxed-widget\"").count(), 4);
}

#[test]
fn only_a_bare_widget_marks_its_shell_frameless() {
    let markup = Widgets::make()
        .widget(ChartWidget::make(ChartKind::Bar).heading("Bare").bare())
        .widget(ChartWidget::make(ChartKind::Bar).heading("Framed"))
        .render_schema_to_string(&ClosureCtx::empty());
    assert_eq!(
        markup.matches("data-kxed-bare=\"true\"").count(),
        1,
        "{markup}"
    );
    assert!(
        markup.find("data-kxed-bare") < markup.find("Bare"),
        "{markup}"
    );
}

#[test]
fn a_third_party_widget_reuses_the_same_card_shell() {
    struct Panel(crate::sdui::widgets::WidgetChrome);

    impl Widget for Panel {
        fn chrome(&self) -> &crate::sdui::widgets::WidgetChrome {
            &self.0
        }

        fn body(&self, _context: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
            sink.buf.push_escaped("panel body");
        }
    }

    let markup = strip_kx_anchors(
        &Widgets::make()
            .widget(Panel(
                crate::sdui::widgets::WidgetChrome::new().heading("Panel"),
            ))
            .render_to_string(),
    );

    assert!(markup.contains("<h2 class=\"kxed-widget-heading\">Panel</h2>"));
    assert!(markup.contains("<div class=\"kxed-widget-body\">panel body</div>"));
}
