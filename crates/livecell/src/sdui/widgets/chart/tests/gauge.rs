use super::{attribute, has_asset, island_payload};
use crate::sdui::widgets::{
    ChartRenderer, ChartTheme, GaugeChart, GaugeIndicator, GaugeSweep, Widgets,
};
use crate::sdui::{ClosureCtx, Color, SchemaComponentExt};
use crate::RenderSsrExt;
use serde_json::json;

fn render(gauge: GaugeChart) -> String {
    gauge.render_to_string()
}

#[test]
fn half_gauge_exposes_meter_accessibility_and_echarts_gauge_option() {
    let gauge = GaugeChart::make(50.0);
    let (markup, assets) = gauge.render_with_assets();
    assert!(has_asset(&assets, "vendor/echarts.min.js"));
    assert!(has_asset(&assets, "echarts-driver.js"));
    assert!(has_asset(&assets, "chart.css"));

    assert_eq!(attribute(&markup, "role"), Some("meter"));
    assert_eq!(attribute(&markup, "aria-label"), Some("Gauge"));
    assert_eq!(attribute(&markup, "aria-valuemin"), Some("0"));
    assert_eq!(attribute(&markup, "aria-valuemax"), Some("100"));
    assert_eq!(attribute(&markup, "aria-valuenow"), Some("50"));
    assert_eq!(attribute(&markup, "aria-valuetext"), Some("50"));
    assert_eq!(attribute(&markup, "data-sweep"), Some("180"));

    let opt = &island_payload(&markup)["option"];
    assert_eq!(opt["series"][0]["type"], "gauge");
    assert_eq!(opt["series"][0]["startAngle"], 180);
    assert_eq!(opt["series"][0]["endAngle"], 0);
    assert_eq!(opt["series"][0]["progress"]["show"], true);
    assert_eq!(opt["series"][0]["pointer"]["show"], false);
    assert_eq!(opt["series"][0]["data"][0]["value"], 50.0);
}

#[test]
fn out_of_range_and_non_finite_values_clamp_option_and_keep_reading() {
    let over = render(GaugeChart::make(150.0));
    assert_eq!(attribute(&over, "aria-valuenow"), Some("100"));
    assert_eq!(attribute(&over, "aria-valuetext"), Some("150"));
    assert_eq!(
        island_payload(&over)["option"]["series"][0]["data"][0]["value"],
        100.0
    );

    for (input, shown) in [
        (-20.0, "-20"),
        (0.0, "0"),
        (f64::NAN, "0"),
        (f64::INFINITY, "0"),
        (f64::NEG_INFINITY, "0"),
    ] {
        let html = render(GaugeChart::make(input));
        assert_eq!(attribute(&html, "aria-valuenow"), Some("0"), "{input}");
        assert_eq!(attribute(&html, "aria-valuetext"), Some(shown), "{input}");
        assert!(
            !html.contains("NaN") && !html.contains("Infinity"),
            "{html}"
        );
    }
}

#[test]
fn invalid_range_falls_back_to_default_zero_to_one_hundred() {
    let shifted = render(GaugeChart::make(100.0).range(50.0, 150.0));
    assert_eq!(attribute(&shifted, "aria-valuemin"), Some("50"));
    assert_eq!(attribute(&shifted, "aria-valuemax"), Some("150"));
    let opt = &island_payload(&shifted)["option"];
    assert_eq!(opt["series"][0]["min"], 50.0);
    assert_eq!(opt["series"][0]["max"], 150.0);

    for (min, max) in [
        (10.0, 10.0),
        (100.0, 0.0),
        (f64::NAN, 5.0),
        (0.0, f64::INFINITY),
    ] {
        let html = render(GaugeChart::make(50.0).range(min, max));
        assert_eq!(attribute(&html, "aria-valuemin"), Some("0"), "{min}..{max}");
        assert_eq!(
            attribute(&html, "aria-valuemax"),
            Some("100"),
            "{min}..{max}"
        );
    }
}

#[test]
fn thresholds_select_active_progress_color_and_axis_color_stops() {
    for (warning, danger) in [(10, 50), (60, 85), (92, 99)] {
        for value in [0, warning - 1, warning, danger - 1, danger, 100] {
            let gauge = || {
                GaugeChart::make(f64::from(value))
                    .threshold(f64::from(danger), Color::Danger)
                    .threshold(f64::NAN, Color::Info)
                    .threshold(f64::from(warning), Color::Warning)
            };
            let progress = island_payload(&render(gauge()));
            let series = &progress["option"]["series"][0];
            let active = if value < warning {
                "var(--kxed-primary)"
            } else if value < danger {
                "var(--kxed-warning)"
            } else {
                "var(--kxed-danger)"
            };
            assert_eq!(series["progress"]["itemStyle"]["color"], active);
            assert_eq!(
                series["axisLine"]["lineStyle"]["color"],
                json!([[1.0, "var(--kxed-subtle)"]])
            );
            let needle = island_payload(&render(gauge().indicator(GaugeIndicator::Needle)));
            assert_eq!(
                needle["option"]["series"][0]["axisLine"]["lineStyle"]["color"],
                json!([
                    [f64::from(warning) / 100.0, "var(--kxed-primary)"],
                    [f64::from(danger) / 100.0, "var(--kxed-warning)"],
                    [1.0, "var(--kxed-danger)"]
                ])
            );
        }
    }
}

#[test]
fn three_quarter_sweep_needle_indicator_and_renderer_options_apply() {
    let html = render(
        GaugeChart::make(50.0)
            .id("cpu-gauge")
            .sweep(GaugeSweep::ThreeQuarter)
            .indicator(GaugeIndicator::Needle)
            .renderer(ChartRenderer::Svg)
            .theme(ChartTheme::Light)
            .unit("%"),
    );
    assert_eq!(attribute(&html, "data-sweep"), Some("270"));
    assert_eq!(GaugeSweep::ThreeQuarter.degrees(), 270.0);
    assert!(html.contains("data-livecell-key=\"island:cpu-gauge\""));

    let payload = island_payload(&html);
    assert_eq!(payload["renderer"], "svg");
    assert_eq!(payload["theme"], "light");
    assert_eq!(payload["meta"]["gaugeUnit"], "%");
    assert_eq!(payload["option"]["series"][0]["startAngle"], 225);
    assert_eq!(payload["option"]["series"][0]["endAngle"], -45);
    assert_eq!(payload["option"]["series"][0]["progress"]["show"], false);
    assert_eq!(payload["option"]["series"][0]["pointer"]["show"], true);
}

#[test]
fn unit_and_label_are_escaped_and_gauge_works_inside_widgets_grid() {
    let html = render(GaugeChart::make(72.0).unit("<km/h>").label("<Speed>"));
    assert_eq!(attribute(&html, "aria-valuetext"), Some("72 &lt;km/h&gt;"));
    assert_eq!(attribute(&html, "aria-label"), Some("&lt;Speed&gt;"));
    assert!(!html.contains("<km/h>") && !html.contains("<Speed>"));

    let grid = crate::sdui::widgets::tests::strip_kx_anchors(
        &Widgets::make()
            .widget(GaugeChart::make(40.0).heading("CPU"))
            .widget(GaugeChart::make(40.0).heading("Hidden").visible(false))
            .render_schema_to_string(&ClosureCtx::empty()),
    );
    assert_eq!(grid.matches("<section class=\"kxed-widget\"").count(), 1);
    assert!(grid.contains("<h2 class=\"kxed-widget-heading\">CPU</h2>"));
    assert!(!grid.contains("Hidden"));
}
