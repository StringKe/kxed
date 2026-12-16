use super::Textarea;

#[test]
fn autosize_hands_its_row_limits_to_the_stylesheet_and_ignores_rows() {
    let html = Textarea::make("bio")
        .rows(3)
        .autosize()
        .min_rows(2)
        .max_rows(6)
        .render_to_string();
    assert!(html.contains("kxed-textarea-autosize"), "{html}");
    assert!(
        html.contains("style=\"--kxed-textarea-min-rows: 2; --kxed-textarea-max-rows: 6\""),
        "{html}"
    );
    assert!(html.contains("rows=\"1\""), "{html}");

    let unbounded = Textarea::make("bio").autosize().render_to_string();
    assert!(!unbounded.contains("style="), "{unbounded}");

    let plain = Textarea::make("bio").rows(3).render_to_string();
    assert!(!plain.contains("kxed-textarea-autosize"), "{plain}");
    assert!(plain.contains("rows=\"3\""), "{plain}");
}

#[test]
fn grammarly_opt_out_writes_all_three_markers_the_extension_reads() {
    let html = Textarea::make("bio").without_grammarly().render_to_string();
    assert!(html.contains("data-gramm=\"false\""), "{html}");
    assert!(html.contains("data-gramm_editor=\"false\""), "{html}");
    assert!(html.contains("data-enable-grammarly=\"false\""), "{html}");
}
