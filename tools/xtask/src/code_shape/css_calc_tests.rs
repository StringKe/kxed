use crate::code_shape::{css_calc, css_tokens};
use std::path::Path;

#[test]
fn unitless_tokens_added_to_lengths_inside_math_functions_are_rejected() {
    for (value, token) in [
        ("calc((var(--kxed-row-height-dense) - var(--kxed-line-height-sm)) / 2) var(--kxed-space-3)", "--kxed-line-height-sm"),
        ("calc((var(--kxed-line-height-sm) - var(--kxed-icon-size-lg)) / 2)", "--kxed-line-height-sm"),
        ("calc(2 * var(--kxed-line-height-xs) + 1px)", "--kxed-line-height-xs"),
        ("max(0px, calc(var(--kxed-space-2) - var(--kxed-font-weight-medium)))", "--kxed-font-weight-medium"),
        ("translateY(calc(1rem + var(--kxed-motion-scale-from)))", "--kxed-motion-scale-from"),
    ] {
        assert_eq!(css_calc::mixed_unitless(value).as_deref(), Some(token), "{value}");
    }
}

#[test]
fn products_numbers_and_values_outside_math_functions_pass() {
    for value in [
        "calc(2 * var(--kxed-space-3) + 2 * var(--kxed-font-size-sm) * var(--kxed-line-height-sm) + var(--kxed-space-1) + 2px)",
        "calc(var(--kxed-font-size-xl) * var(--kxed-line-height-xl))",
        "calc((var(--kxed-row-height-dense) - var(--kxed-line-box-sm)) / 2) var(--kxed-space-3)",
        "calc(var(--kxed-z-dropdown) + 1)",
        "var(--kxed-font-weight-medium) var(--kxed-font-size-sm) / var(--kxed-line-height-sm) var(--kxed-font)",
        "var(--kxed-line-height-sm, 1.5)",
        "rgb(0 0 0 / 50%)",
        "calc(100% - var(--kxed-space-4))",
    ] {
        assert_eq!(css_calc::mixed_unitless(value), None, "{value}");
    }
}

#[test]
fn component_css_reports_the_line_and_custom_properties_are_checked() {
    let lines = [
        ".kxed-menu-heading {",
        "  padding: calc((var(--kxed-row-height-dense) - var(--kxed-line-height-xs)) / 2) var(--kxed-space-3);",
        "  --kxed-local-gap: calc(var(--kxed-space-1) + var(--kxed-line-height-sm));",
        "  margin-block: calc((var(--kxed-line-box-sm) - var(--kxed-icon-button-md)) / 2);",
        "}",
    ];
    let failures = css_tokens::failures(Path::new("plugins/livecell/sdui/assets/menu.css"), &lines);
    let flagged: Vec<_> = failures
        .iter()
        .map(|failure| failure.split(':').nth(1).unwrap())
        .collect();
    assert_eq!(flagged, ["2", "3"], "{failures:?}");
    assert!(
        failures[0].contains("--kxed-line-height-xs"),
        "{failures:?}"
    );
}

#[test]
fn unitless_tokens_are_derived_from_token_values() {
    let source = ":root {\n  --kxed-opacity-disabled: 0.4;\n  --kxed-ratio-wide: calc(16 / 9);\n  --kxed-space-3: 0.75rem;\n  --kxed-duration-fast: 0s;\n  --kxed-motion-shift: 0.5rem;\n}\n@media (prefers-reduced-motion: reduce) {\n  :root {\n    --kxed-motion-shift: 0;\n  }\n}\n";
    let names: Vec<_> = css_calc::unitless_tokens(source).into_iter().collect();
    assert_eq!(names, ["--kxed-opacity-disabled", "--kxed-ratio-wide"]);
}

#[test]
fn a_new_unitless_token_is_checked_without_editing_the_rules() {
    let unitless = css_calc::unitless_tokens("--kxed-opacity-disabled: 0.4;\n");
    let mixed = css_calc::mixed_unitless_in("calc(var(--kxed-opacity-disabled) - 1px)", &unitless);
    assert_eq!(mixed.as_deref(), Some("--kxed-opacity-disabled"));
}

#[test]
fn design_tokens_cover_the_unitless_families_and_exclude_lengths() {
    for value in [
        "calc(1rem + var(--kxed-line-height-sm))",
        "calc(1rem + var(--kxed-font-weight-medium))",
        "calc(1rem + var(--kxed-z-dropdown))",
        "calc(1rem + var(--kxed-motion-scale-from))",
        "calc(1rem + var(--kxed-motion-scale-y-from))",
    ] {
        assert!(css_calc::mixed_unitless(value).is_some(), "{value}");
    }
    for value in [
        "calc(1rem + var(--kxed-line-box-sm))",
        "calc(1rem + var(--kxed-motion-shift))",
        "calc(1rem + var(--kxed-space-3))",
    ] {
        assert_eq!(css_calc::mixed_unitless(value), None, "{value}");
    }
}
