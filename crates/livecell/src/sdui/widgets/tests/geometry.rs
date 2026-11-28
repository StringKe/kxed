//! 坐标计算与数值格式化：定界、归一化与写进属性的最终字符串。

use crate::sdui::widgets::{svg_number, tick_label, Bounds, Plot};

#[test]
fn bounds_skip_non_finite_values_and_report_nothing_without_data() {
    let bounds = Bounds::of([f64::NAN, f64::INFINITY, 3.0, -1.0]).expect("finite values");

    assert_eq!(bounds.min(), -1.0);
    assert_eq!(bounds.max(), 3.0);
    assert_eq!(bounds.span(), 4.0);
    assert!(Bounds::of([f64::NAN, f64::NEG_INFINITY]).is_none());
    assert!(Bounds::of([]).is_none());
}

#[test]
fn bounds_pad_a_zero_span_and_clamp_every_ratio() {
    let flat = Bounds::new(2.0, 2.0).padded();
    assert_eq!((flat.min(), flat.max()), (1.0, 3.0));
    assert_eq!(flat.ratio(2.0), 0.5);

    let range = Bounds::new(0.0, 10.0);
    assert_eq!(range.ratio(20.0), 1.0);
    assert_eq!(range.ratio(-5.0), 0.0);
    assert_eq!(range.ratio(f64::NAN), 0.5);

    // 跨度溢出成无穷时退回中线，极端数据画成一条平线而不是 NaN 坐标。
    assert_eq!(Bounds::new(f64::MIN, f64::MAX).ratio(0.0), 0.5);
    assert_eq!(Bounds::new(5.0, 9.0).including_zero().min(), 0.0);
}

#[test]
fn plot_places_ticks_bands_and_the_baseline_inside_the_insets() {
    let plot = Plot::new(100.0, 50.0, Bounds::new(-5.0, 5.0)).with_insets(10.0, 5.0, 10.0, 5.0);

    assert_eq!((plot.left(), plot.top()), (10.0, 5.0));
    assert_eq!((plot.right(), plot.bottom()), (90.0, 45.0));
    assert_eq!((plot.inner_width(), plot.inner_height()), (80.0, 40.0));
    assert_eq!(plot.x(0, 1), 50.0);
    assert_eq!(plot.x(0, 4), 10.0);
    assert_eq!(plot.x(3, 4), 90.0);
    assert_eq!(plot.band(0, 4), (10.0, 20.0));
    assert_eq!(plot.band(3, 4), (70.0, 20.0));
    assert_eq!(plot.y(5.0), 5.0);
    assert_eq!(plot.y(-5.0), 45.0);
    assert_eq!(plot.baseline(), 25.0);
    assert_eq!(plot.width(), 100.0);
    assert_eq!(plot.height(), 50.0);
    assert_eq!(plot.bounds().max(), 5.0);
}

#[test]
fn an_index_past_the_last_tick_stays_inside_the_plot() {
    let plot = Plot::new(100.0, 50.0, Bounds::new(0.0, 1.0));

    assert_eq!(plot.x(9, 3), plot.x(2, 3));
    assert_eq!(plot.band(9, 3).0, plot.band(2, 3).0);
    assert_eq!(plot.band(0, 0), (0.0, 100.0));
}

#[test]
fn attribute_numbers_are_finite_and_trimmed() {
    assert_eq!(svg_number(f64::NAN), "0");
    assert_eq!(svg_number(f64::INFINITY), "0");
    assert_eq!(svg_number(f64::NEG_INFINITY), "0");
    assert_eq!(svg_number(-0.001), "0");
    assert_eq!(svg_number(2.0), "2");
    assert_eq!(svg_number(1.5), "1.5");
    assert_eq!(svg_number(-3.128), "-3.13");
    assert_eq!(svg_number(1.0e12), "1000000");
}

#[test]
fn tick_labels_switch_to_exponent_notation_outside_a_readable_range() {
    assert_eq!(tick_label(f64::NAN), "0");
    assert_eq!(tick_label(0.0), "0");
    assert_eq!(tick_label(1500.0), "1500");
    assert_eq!(tick_label(-2.5), "-2.5");
    assert_eq!(tick_label(1.0e9), "1.00e9");
    assert_eq!(tick_label(1.0e-6), "1.00e-6");
}
