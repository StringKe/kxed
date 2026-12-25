use crate::sdui::ClosureCtx;
use crate::sdui::widgets::{
    ChartKind, ChartSeries, ChartWidget, GaugeChart, GaugeIndicator, GaugeSweep, SliceLabels,
};
use serde_json::Value;

fn ratio(value: &Value) -> f64 {
    value
        .as_str()
        .and_then(|v| v.strip_suffix('%'))
        .expect("percentage")
        .parse::<f64>()
        .unwrap()
        / 100.0
}

fn outer_radius(series: &Value) -> f64 {
    let radius = &series["radius"];
    if let Some(ring) = radius.as_array() {
        assert!(ratio(&ring[0]) < ratio(&ring[1]));
        ratio(&ring[1])
    } else {
        ratio(radius)
    }
}

#[test]
fn showing_slice_labels_preserves_data_and_reserves_space_for_text() {
    for kind in [ChartKind::Pie, ChartKind::Doughnut] {
        for legend in [true, false] {
            for count in [1, 2, 12] {
                let series = |labels| {
                    let mut chart = ChartWidget::make(kind).slice_labels(labels);
                    if !legend {
                        chart = chart.without_legend();
                    }
                    for i in 1..=count {
                        chart = chart.series(ChartSeries::new(format!("Item {i}"), [f64::from(i)]));
                    }
                    chart.to_echarts_option().expect("pie option")["series"][0].take()
                };
                let hidden = series(SliceLabels::Hidden);
                for labels in [SliceLabels::Percent, SliceLabels::Value] {
                    let shown = series(labels);
                    assert_eq!(shown["data"], hidden["data"]);
                    assert_eq!(shown["label"]["show"], true);
                    assert!(
                        outer_radius(&shown) < outer_radius(&hidden),
                        "{kind:?} {labels:?} {:?} vs {:?}",
                        shown["radius"],
                        hidden["radius"]
                    );
                    assert_eq!(shown["avoidLabelOverlap"], true);
                    assert_eq!(shown["labelLayout"]["hideOverlap"], true);
                }
            }
        }
    }
}

#[test]
fn gauge_arc_fits_portrait_square_and_landscape_canvases() {
    for sweep in [GaugeSweep::Half, GaugeSweep::ThreeQuarter] {
        for indicator in [GaugeIndicator::Arc, GaugeIndicator::Needle] {
            let option = GaugeChart::make(50.0)
                .sweep(sweep)
                .indicator(indicator)
                .to_echarts_option(&ClosureCtx::empty());
            let series = &option["series"][0];
            let end = series["endAngle"].as_i64().expect("end angle");
            let start = series["startAngle"].as_i64().expect("start angle");
            assert!(start > end);
            for (width, height) in [(160_f64, 220_f64), (220.0, 220.0), (640.0, 220.0)] {
                let cx = width * ratio(&series["center"][0]);
                let cy = height * ratio(&series["center"][1]);
                let radius = width.min(height) * ratio(&series["radius"]) / 2.0;
                assert!(radius > 0.0);
                for degrees in end..=start {
                    let (sin, cos) = (degrees as f64).to_radians().sin_cos();
                    let x = cx + radius * cos;
                    let y = cy - radius * sin;
                    assert!(
                        (0.0..=width).contains(&x) && (0.0..=height).contains(&y),
                        "{sweep:?} {indicator:?} {width}×{height} at {degrees}°: ({x}, {y})"
                    );
                }
            }
        }
    }
}
