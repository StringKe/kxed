use super::Slider;

#[test]
fn range_and_decimal_places_land_on_the_custom_slider_contract() {
    let html = Slider::make("ratio")
        .range("0", "1")
        .decimal_places(2)
        .value("0.25")
        .render_to_string();
    assert!(!html.contains("type=\"range\""), "{html}");
    assert!(html.contains("type=\"hidden\""), "{html}");
    assert!(html.contains("data-livecell-slider"), "{html}");
    assert!(html.contains("data-min=\"0\""), "{html}");
    assert!(html.contains("data-max=\"1\""), "{html}");
    assert!(html.contains("data-step=\"0.01\""), "{html}");
    assert!(html.contains("value=\"0.25\""), "{html}");
    assert!(html.contains("role=\"slider\""), "{html}");
    assert!(html.contains("aria-valuemin=\"0\""), "{html}");
    assert!(html.contains("aria-valuemax=\"1\""), "{html}");
    assert!(html.contains("aria-valuenow=\"0.25\""), "{html}");
    assert!(html.contains("kxed-slider-tooltip"), "{html}");
}

#[test]
fn filled_track_publishes_percentage_variable_and_class() {
    let html = Slider::make("volume")
        .range("20", "40")
        .value("25")
        .fill_track()
        .render_to_string();
    assert!(html.contains("style=\"--kxed-slider-fill:25%\""), "{html}");
    assert!(html.contains("kxed-slider-filled"), "{html}");
    assert!(html.contains("kxed-slider-bar"), "{html}");
}

#[test]
fn out_of_range_values_never_leave_the_track() {
    let html = Slider::make("volume")
        .range("0", "10")
        .value("99")
        .fill_track()
        .render_to_string();
    assert!(html.contains("--kxed-slider-fill:100%"), "{html}");
}

#[test]
fn automatic_pips_render_custom_marks_and_labels_without_datalist() {
    let html = Slider::make("volume")
        .range("0", "100")
        .step("1")
        .value("50")
        .with_pips()
        .render_to_string();
    assert!(!html.contains("<datalist"), "{html}");
    assert_eq!(
        html.matches("class=\"kxed-slider-mark\"").count(),
        11,
        "{html}"
    );
    assert_eq!(
        html.matches("class=\"kxed-slider-pip\"").count(),
        11,
        "{html}"
    );
    assert!(html.contains("data-kxed-mark-value=\"100\""), "{html}");
}

#[test]
fn labelled_pips_keep_the_authored_text() {
    let html = Slider::make("mood")
        .range("0", "2")
        .pips_labelled([("0", "Low"), ("2", "High")])
        .render_to_string();
    assert!(!html.contains("<datalist"), "{html}");
    assert!(html.contains(">Low<"), "{html}");
    assert!(html.contains(">High<"), "{html}");
    assert_eq!(
        html.matches("class=\"kxed-slider-pip\"").count(),
        2,
        "{html}"
    );
    assert_eq!(
        html.matches("class=\"kxed-slider-mark\"").count(),
        2,
        "{html}"
    );
    assert!(
        html.contains("data-kxed-pip-value=\"0\" style=\"--kxed-mark-pos:0%\""),
        "{html}"
    );
    assert!(
        html.contains("data-kxed-pip-value=\"2\" style=\"--kxed-mark-pos:100%\""),
        "{html}"
    );
}

#[test]
fn plain_disabled_and_readonly_sliders_set_state_attributes() {
    let plain = Slider::make("volume").render_to_string();
    assert!(!plain.contains("<datalist"), "{plain}");
    assert!(!plain.contains("kxed-slider-pips"), "{plain}");
    assert!(plain.contains("tabindex=\"0\""), "{plain}");

    let disabled = Slider::make("volume").disabled().render_to_string();
    assert!(disabled.contains("data-disabled=\"true\""), "{disabled}");
    assert!(disabled.contains("aria-disabled=\"true\""), "{disabled}");
    assert!(disabled.contains("tabindex=\"-1\""), "{disabled}");

    let readonly = Slider::make("volume").readonly().render_to_string();
    assert!(readonly.contains("data-readonly=\"true\""), "{readonly}");
    assert!(readonly.contains("aria-readonly=\"true\""), "{readonly}");
    assert!(readonly.contains("tabindex=\"-1\""), "{readonly}");
}

#[test]
fn error_and_descriptions_reach_the_focusable_thumb() {
    let html = Slider::make("volume")
        .required()
        .helper_text("Loudness")
        .tooltip("Percent")
        .error("Too loud")
        .render_to_string();
    let at = html.find("role=\"slider\"").expect("thumb renders");
    let start = html[..at].rfind('<').expect("tag opens");
    let thumb = &html[start..at + html[at..].find('>').expect("tag closes")];
    assert!(thumb.contains("aria-invalid=\"true\""), "{thumb}");
    assert!(
        thumb.contains("aria-describedby=\"volume-error volume-helper kxed-tooltip-field-volume\""),
        "{thumb}"
    );
    // slider 角色不认 aria-required。
    assert!(!thumb.contains("aria-required"), "{thumb}");
}

#[test]
fn slider_size_lands_on_the_control_and_defaults_to_md() {
    let default = Slider::make("volume").render_to_string();
    assert_eq!(
        default.matches("data-kxed-size=\"md\"").count(),
        1,
        "{default}"
    );

    let small = Slider::make("volume")
        .size(crate::sdui::Size::Sm)
        .render_to_string();
    assert!(!small.contains("data-kxed-size"), "{small}");
}
