//! widget 合同测试：断言渲染出的 HTML 与 SVG，不断言实现细节。

mod chart;
mod display;
mod geometry;
mod stat;
mod state;

use crate::sdui::widgets::{ChartKind, ChartWidget, Stat, StatWidget, Widget, Widgets};
use crate::sdui::{ClosureCtx, SchemaComponent};

#[test]
fn grid_wraps_every_visible_card_and_writes_the_column_span() {
    let markup = Widgets::make()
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
        .render()
        .into_string();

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
    let markup = StatWidget::make()
        .stat(Stat::make("Total", "1"))
        .footer(crate::sdui::Html::text("updated just now"))
        .render()
        .into_string();

    assert!(!markup.contains("grid-column"));
    assert!(markup.contains("<div class=\"kxed-widget-footer\">updated just now</div>"));
}

#[test]
fn the_extra_slot_sits_in_the_header_after_the_title_block() {
    let markup = ChartWidget::make(ChartKind::Line)
        .heading("Revenue")
        .extra(crate::sdui::Html::text("View details"))
        .render()
        .into_string();
    let bare = ChartWidget::make(ChartKind::Line)
        .extra(crate::sdui::Html::text("Drill down"))
        .render()
        .into_string();

    assert!(markup.contains("<h2 class=\"kxed-widget-heading\">Revenue</h2><div class=\"kxed-widget-extra\">View details</div></div>"));
    assert!(bare.contains(
        "<div class=\"kxed-widget-header\"><div class=\"kxed-widget-extra\">Drill down</div></div>"
    ));
    let plain = ChartWidget::make(ChartKind::Line).render().into_string();
    assert!(!plain.contains("kxed-widget-header"));
}

#[test]
fn headings_and_labels_are_escaped_before_they_reach_the_card() {
    let markup = StatWidget::make()
        .heading("<b>ops</b>")
        .stat(Stat::make("<i>label</i>", "<script>"))
        .render()
        .into_string();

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
    let markup = widgets.render_schema(&ClosureCtx::empty()).into_string();
    assert_eq!(markup.matches("<section class=\"kxed-widget\"").count(), 4);
}

#[test]
fn a_third_party_widget_reuses_the_same_card_shell() {
    struct Panel(crate::sdui::widgets::WidgetChrome);

    impl Widget for Panel {
        fn chrome(&self) -> &crate::sdui::widgets::WidgetChrome {
            &self.0
        }

        fn body(&self, _context: &ClosureCtx<'_>) -> crate::sdui::Html {
            crate::sdui::Html::text("panel body")
        }
    }

    let markup = Widgets::make()
        .widget(Panel(
            crate::sdui::widgets::WidgetChrome::new().heading("Panel"),
        ))
        .render()
        .into_string();

    assert!(markup.contains("<h2 class=\"kxed-widget-heading\">Panel</h2>"));
    assert!(markup.contains("<div class=\"kxed-widget-body\">panel body</div>"));
}
