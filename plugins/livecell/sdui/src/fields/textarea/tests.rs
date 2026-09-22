use super::Textarea;

#[test]
fn autosize_is_a_class_hook_rather_than_a_measuring_script() {
    let html = Textarea::make("bio")
        .rows(3)
        .autosize()
        .render()
        .into_string();
    assert!(html.contains("kxed-textarea-autosize"), "{html}");
    assert!(html.contains("rows=\"3\""), "{html}");
    assert!(!html.contains("x-on:input"), "{html}");

    let plain = Textarea::make("bio").render().into_string();
    assert!(!plain.contains("kxed-textarea-autosize"), "{plain}");
}

#[test]
fn grammarly_opt_out_writes_all_three_markers_the_extension_reads() {
    let html = Textarea::make("bio")
        .disable_grammarly()
        .render()
        .into_string();
    assert!(html.contains("data-gramm=\"false\""), "{html}");
    assert!(html.contains("data-gramm_editor=\"false\""), "{html}");
    assert!(html.contains("data-enable-grammarly=\"false\""), "{html}");
}
