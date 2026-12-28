use crate::code_shape::css_media;
use std::path::Path;

const COMPONENT: &str = "crates/livecell/web/src/components/select/pickers.css";

fn count(path: &str, line: &str) -> usize {
    css_media::failures(Path::new(path), &[line]).len()
}

#[test]
fn legacy_min_and_max_width_are_rejected() {
    assert_eq!(count(COMPONENT, "@media (max-width: 36rem) {"), 1);
    assert_eq!(count(COMPONENT, "@media (min-width: 48rem) {"), 1);
    assert_eq!(
        count(COMPONENT, "@media not all and (max-width: 36rem) {"),
        1
    );
}

#[test]
fn inclusive_upper_and_exclusive_lower_bounds_are_rejected() {
    assert_eq!(count(COMPONENT, "@media (width <= 36rem) {"), 1);
    assert_eq!(count(COMPONENT, "@media (width > 48rem) {"), 1);
}

#[test]
fn widths_outside_the_five_breakpoints_are_rejected() {
    for line in [
        "@media (width < 40rem) {",
        "@media (width >= 64rem) {",
        "@media (width >= 36.0625rem) {",
        "@media (width >= 36em) {",
    ] {
        assert_eq!(count(COMPONENT, line), 1, "{line}");
    }
}

#[test]
fn the_text_size_adjust_file_keeps_its_own_width() {
    assert_eq!(
        count(
            "crates/livecell/web/src/foundation/livecell.css",
            "@media (width <= 31.25em) {"
        ),
        0
    );
    assert_eq!(count(COMPONENT, "@media (width <= 31.25em) {"), 1);
}

#[test]
fn the_five_breakpoints_in_the_two_range_forms_pass() {
    for line in [
        "@media (width < 36rem) {",
        "@media (width >= 36rem) {",
        "@media (width < 48rem) {",
        "@media (width >= 62rem) {",
        "@media (width >= 75rem) {",
        "@media (width < 88rem) {",
        "@media (width < 36rem), (pointer: coarse) {",
        "@media (prefers-reduced-motion: reduce) {",
    ] {
        assert_eq!(count(COMPONENT, line), 0, "{line}");
    }
}

#[test]
fn container_queries_and_other_scopes_are_ignored() {
    assert_eq!(count(COMPONENT, "@container kxed (width >= 36rem) {"), 0);
    assert_eq!(
        count("crates/plugins/src/a.css", "@media (max-width: 40rem) {"),
        0
    );
}
