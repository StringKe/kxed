use super::Slider;

#[test]
fn range_and_decimal_places_land_on_the_native_constraints() {
    let html = Slider::make("ratio")
        .range("0", "1")
        .decimal_places(2)
        .value("0.25")
        .render()
        .into_string();
    assert!(html.contains("min=\"0\""), "{html}");
    assert!(html.contains("max=\"1\""), "{html}");
    assert!(html.contains("step=\"0.01\""), "{html}");
    assert!(html.contains("value=\"0.25\""), "{html}");
}

#[test]
fn filled_track_only_publishes_a_percentage_variable() {
    let html = Slider::make("volume")
        .range("20", "40")
        .value("25")
        .fill_track()
        .render()
        .into_string();
    assert!(html.contains("style=\"--kxed-slider-fill:25%\""), "{html}");
    assert!(html.contains("kxed-slider-filled"), "{html}");

    let plain = Slider::make("volume").render().into_string();
    assert!(!plain.contains("--kxed-slider-fill"), "{plain}");
}

#[test]
fn out_of_range_values_never_leave_the_track() {
    let html = Slider::make("volume")
        .range("0", "10")
        .value("99")
        .fill_track()
        .render()
        .into_string();
    assert!(html.contains("--kxed-slider-fill:100%"), "{html}");
}

#[test]
fn automatic_pips_stay_capped_and_drive_the_native_datalist() {
    let html = Slider::make("volume")
        .range("0", "100")
        .step("1")
        .with_pips()
        .render()
        .into_string();
    assert!(html.contains("list=\"volume-pips\""), "{html}");
    assert!(html.contains("id=\"volume-pips\""), "{html}");
    assert_eq!(
        html.matches("class=\"kxed-slider-pip\"").count(),
        11,
        "{html}"
    );
    assert!(html.contains("label=\"100\""), "{html}");
}

#[test]
fn labelled_pips_keep_the_authored_text() {
    let html = Slider::make("mood")
        .range("0", "2")
        .pips_labelled([("0", "Low"), ("2", "High")])
        .render()
        .into_string();
    assert!(html.contains("label=\"Low\""), "{html}");
    assert!(html.contains(">High<"), "{html}");
    assert_eq!(
        html.matches("class=\"kxed-slider-pip\"").count(),
        2,
        "{html}"
    );
}

#[test]
fn a_plain_slider_keeps_the_bare_range_input() {
    let html = Slider::make("volume").render().into_string();
    assert!(!html.contains("<datalist"), "{html}");
    assert!(!html.contains("kxed-slider-pips"), "{html}");
}
