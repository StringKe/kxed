use super::attribute;
use crate::sdui::widgets::{GaugeChart, GaugeIndicator, GaugeSweep, Widgets};
use crate::sdui::{ClosureCtx, Color, SchemaComponent};

const HALF_RAIL: &str = "d=\"M 16 100 A 84 84 0 0 1 184 100\"";

fn render(gauge: GaugeChart) -> String {
    gauge.render().into_string()
}

#[test]
fn a_half_gauge_is_a_meter_with_a_progress_arc_up_to_the_value() {
    let html = render(GaugeChart::make(50.0));

    assert_eq!(attribute(&html, "role"), Some("meter"));
    assert_eq!(attribute(&html, "aria-label"), Some("Gauge"));
    assert_eq!(attribute(&html, "aria-valuemin"), Some("0"));
    assert_eq!(attribute(&html, "aria-valuemax"), Some("100"));
    assert_eq!(attribute(&html, "aria-valuenow"), Some("50"));
    assert_eq!(attribute(&html, "aria-valuetext"), Some("50"));
    assert_eq!(attribute(&html, "data-sweep"), Some("180"));
    assert!(html.contains("viewBox=\"0 0 200 122\""));
    assert!(html.contains(&format!("<path class=\"kxed-gauge-rail\" {HALF_RAIL} fill=\"none\" stroke-width=\"16\" style=\"stroke:var(--kxed-gauge-rail, var(--kxed-subtle))\">")));
    assert!(html.contains("<path class=\"kxed-gauge-value-arc kxed-color-primary\" d=\"M 16 100 A 84 84 0 0 1 100 16\" fill=\"none\" stroke-width=\"16\" style=\"stroke:var(--kxed-primary)\">"));
    assert!(html.contains("<text class=\"kxed-gauge-value\" font-size=\"32\" style=\"fill:var(--kxed-gauge-ink, var(--kxed-text))\" text-anchor=\"middle\" x=\"100\" y=\"92\">50</text>"));
    assert!(html.contains("<text text-anchor=\"middle\" x=\"16\" y=\"116\">0</text>"));
    assert!(html.contains("<text text-anchor=\"middle\" x=\"184\" y=\"116\">100</text>"));
}

#[test]
fn out_of_range_and_non_finite_values_clamp_the_geometry_but_keep_the_reading() {
    let over = render(GaugeChart::make(150.0));
    assert_eq!(attribute(&over, "aria-valuenow"), Some("100"));
    assert_eq!(attribute(&over, "aria-valuetext"), Some("150"));
    assert_eq!(over.matches(HALF_RAIL).count(), 2);
    assert!(over.contains(">150</text>"));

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
        assert!(!html.contains("kxed-gauge-value-arc"), "{input}: {html}");
        assert!(!html.contains("NaN") && !html.contains("inf"), "{html}");
    }
}

#[test]
fn an_invalid_range_falls_back_to_zero_to_one_hundred() {
    let shifted = render(GaugeChart::make(100.0).range(50.0, 150.0));
    assert_eq!(attribute(&shifted, "aria-valuemin"), Some("50"));
    assert_eq!(attribute(&shifted, "aria-valuemax"), Some("150"));
    assert!(shifted.contains("d=\"M 16 100 A 84 84 0 0 1 100 16\""));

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
fn thresholds_color_the_rim_and_the_active_segment_colors_the_arc() {
    let gauge = |value: f64| {
        GaugeChart::make(value)
            .threshold(85.0, Color::Danger)
            .threshold(-50.0, Color::Success)
            .threshold(f64::NAN, Color::Info)
            .threshold(60.0, Color::Warning)
            .threshold(60.0, Color::Gray)
    };
    let hot = render(gauge(90.0));
    let calm = render(gauge(30.0));
    let below = render(GaugeChart::make(10.0).threshold(20.0, Color::Warning));

    assert_eq!(hot.matches("class=\"kxed-gauge-segment ").count(), 3);
    assert!(hot.contains("<path class=\"kxed-gauge-segment kxed-color-success\" d=\"M 5 100 A 95 95 0 0 1 129.36 9.65\" fill=\"none\" stroke-width=\"4\" style=\"stroke:var(--kxed-success)\">"));
    assert!(!hot.contains("kxed-color-info"));
    assert!(hot.contains("class=\"kxed-gauge-value-arc kxed-color-danger\""));
    assert!(calm.contains("class=\"kxed-gauge-value-arc kxed-color-success\""));
    assert!(below.contains("class=\"kxed-gauge-value-arc kxed-color-primary\""));
    let custom = render(GaugeChart::make(10.0).color(Color::Info));
    assert!(custom.contains("style=\"stroke:var(--kxed-info)\""));
}

#[test]
fn a_three_quarter_gauge_uses_the_large_arc_flag_for_its_rail() {
    let html = render(GaugeChart::make(50.0).sweep(GaugeSweep::ThreeQuarter));

    assert_eq!(attribute(&html, "data-sweep"), Some("270"));
    assert!(html.contains("viewBox=\"0 0 200 181.4\""));
    assert!(html.contains("d=\"M 40.6 159.4 A 84 84 0 1 1 159.4 159.4\""));
    assert!(html.contains("d=\"M 40.6 159.4 A 84 84 0 0 1 100 16\""));
    assert!(html.contains("<text text-anchor=\"middle\" x=\"40.6\" y=\"175.4\">0</text>"));
    assert_eq!(GaugeSweep::ThreeQuarter.degrees(), 270.0);
}

#[test]
fn a_needle_gauge_paints_segments_as_the_band_and_points_at_the_value() {
    let html = render(
        GaugeChart::make(50.0)
            .indicator(GaugeIndicator::Needle)
            .threshold(0.0, Color::Success)
            .threshold(80.0, Color::Danger),
    );
    let floor = render(GaugeChart::make(-10.0).indicator(GaugeIndicator::Needle));

    assert!(!html.contains("kxed-gauge-value-arc"));
    assert!(html.contains("class=\"kxed-gauge-segment kxed-color-success\" d=\"M 16 100 A 84 84 0 0 1 167.96 50.63\" fill=\"none\" stroke-width=\"16\""));
    assert!(html.contains("<line style=\"stroke:var(--kxed-gauge-ink, var(--kxed-text));stroke-width:3;stroke-linecap:round\" x1=\"100\" x2=\"100\" y1=\"100\" y2=\"32\">"));
    assert!(html.contains("viewBox=\"0 0 200 146\""));
    assert!(html.contains("y=\"138\">50</text>"));
    assert!(floor.contains("x2=\"32\" y1=\"100\" y2=\"100\""));
}

#[test]
fn the_gauge_ships_a_stylesheet_whose_variables_the_theme_can_override() {
    let html = GaugeChart::make(40.0).render();
    let css = html.assets().file("gauge.css").expect("gauge stylesheet");
    for variable in [
        "--kxed-gauge-size",
        "--kxed-gauge-axis",
        "--kxed-gauge-value-weight",
    ] {
        assert!(css.contains(&format!("var({variable},")), "{variable}");
    }
    let markup = html.into_string();
    assert!(markup.contains("var(--kxed-gauge-rail, var(--kxed-subtle))"));
    assert!(markup.contains("var(--kxed-gauge-ink, var(--kxed-text))"));
}

#[test]
fn unit_and_label_are_escaped_in_the_figure_and_the_accessible_text() {
    let html = render(GaugeChart::make(72.0).unit("<km/h>").label("<Speed>"));

    assert!(html.contains("<tspan dx=\"3\" font-size=\"14\">&lt;km/h&gt;</tspan>"));
    assert_eq!(attribute(&html, "aria-valuetext"), Some("72 &lt;km/h&gt;"));
    assert_eq!(attribute(&html, "aria-label"), Some("&lt;Speed&gt;"));
    assert!(!html.contains("<km/h>") && !html.contains("<Speed>"));
}

#[test]
fn the_gauge_is_a_widget_card_that_can_be_hidden() {
    let grid = Widgets::make()
        .widget(GaugeChart::make(40.0).heading("CPU"))
        .widget(GaugeChart::make(40.0).heading("Hidden").visible(false))
        .render_schema(&ClosureCtx::empty())
        .into_string();
    let direct = GaugeChart::make(40.0)
        .render_schema(&ClosureCtx::empty())
        .into_string();

    assert_eq!(grid.matches("<section class=\"kxed-widget\"").count(), 1);
    assert!(grid.contains("<h2 class=\"kxed-widget-heading\">CPU</h2>"));
    assert!(!grid.contains("Hidden"));
    assert!(direct.contains("role=\"meter\""));
}
