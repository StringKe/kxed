use crate::code_shape::css_tokens;
use std::path::Path;

const COMPONENT: &str = "crates/livecell/web/src/components/select/pickers.css";

fn flagged(path: &str, lines: &[&str]) -> Vec<String> {
    css_tokens::failures(Path::new(path), lines)
        .iter()
        .map(|failure| failure.split(':').nth(1).unwrap().to_owned())
        .collect()
}

#[test]
fn literal_heights_durations_layers_colors_and_keyframes_are_rejected() {
    let lines = [
        ".kxed-picker {",
        "  min-height: 2.125rem;",
        "  transition: opacity 0.2s var(--kxed-ease-out);",
        "  animation: kxed-picker-spin 700ms linear infinite;",
        "  z-index: 1100;",
        "  border-color: #228be6;",
        "  padding: 0.45rem var(--kxed-space-3);",
        "}",
        "@keyframes kxed-picker-spin {",
    ];
    assert_eq!(
        flagged(COMPONENT, &lines),
        ["2", "3", "4", "5", "6", "7", "9"]
    );
}

/// 格式化器把长值拆到后续行，字面量仍算在属性所在的那一行。
#[test]
fn literals_in_wrapped_values_are_reported_at_their_property() {
    let lines = [
        ".kxed-picker {",
        "  transition:",
        "    opacity var(--kxed-duration-mid),",
        "    transform 200ms; /* 说明 */",
        "  background:",
        "    linear-gradient(var(--kxed-surface), #fff),",
        "    var(--kxed-canvas);",
        "  transition:",
        "    opacity var(--kxed-duration-mid),",
        "    transform var(--kxed-duration-mid);",
        "}",
        ".kxed-picker:hover,",
        ".kxed-picker:focus-visible { z-index: 1100 }",
    ];
    assert_eq!(flagged(COMPONENT, &lines), ["2", "5", "13"]);
}

#[test]
fn token_references_pass() {
    let lines = [
        ".kxed-picker {",
        "  min-height: var(--kxed-control-height-md);",
        "  height: 1px;",
        "  transition: opacity var(--kxed-duration-mid) cubic-bezier(0.23, 1, 0.32, 1), width 0s var(--kxed-delay-busy);",
        "  animation: kxed-spin var(--kxed-loop-spin) linear infinite;",
        "  z-index: var(--kxed-z-dropdown);",
        "  z-index: 2;",
        "  margin: calc(-1 * var(--kxed-space-half)) 0 var(--kxed-space-3);",
        "  padding-inline: var(--kxed-space-5);",
        "  inset: 0 auto auto 0;",
        "  letter-spacing: 0.1em;",
        "  text-underline-offset: 0.15em;",
        "  width: var(--kxed-icon-size-sm);",
        "  color: var(--kxed-primary-text);",
        "  background: url(#fade-mask);",
        "  font-size: var(--kxed-font-size-sm);",
        "  font-size: inherit;",
        "}",
        ".kxed-picker:hover,",
        ".kxed-picker-option:focus-visible { outline-offset: var(--kxed-focus-offset-inset); }",
    ];
    assert!(
        flagged(COMPONENT, &lines).is_empty(),
        "{:?}",
        flagged(COMPONENT, &lines)
    );
}

#[test]
fn comments_selectors_and_custom_property_names_are_not_declarations() {
    let lines = [
        "/* 折角转动时长 200ms，",
        "   骨架 1.5s 呼吸，height: 3rem 只是说明。 */",
        ".kxed-a:hover > .kxed-b { gap: var(--kxed-space-2); } /* z-index: 900 */",
        "  --kxed-sidebar-width: 16rem;",
        "  --kxed-tone: #fff;",
    ];
    assert_eq!(flagged(COMPONENT, &lines), ["5"]);
}

#[test]
fn small_widths_and_custom_property_sizes_off_the_ladder_are_rejected() {
    let lines = [
        ".kxed-check::before {",
        "  width: 0.3125rem;",
        "  --kxed-slider-track-height: 0.375rem;",
        "  max-inline-size: min(22rem, calc(100vw - 1.25rem));",
        "  width: 0.75rem;",
        "  min-width: 2rem;",
        "  --kxed-overlay-size: 27.5rem;",
        "  max-width: 0rem;",
        "  --kxed-thumb: calc(var(--kxed-check-size) * 0.3);",
        "  border-width: 0.0625rem;",
        "}",
    ];
    assert_eq!(flagged(COMPONENT, &lines), ["2", "3", "4"]);
    assert!(flagged("crates/livecell/web/src/foundation/tokens.css", &lines).is_empty());
    assert!(
        flagged(
            "crates/livecell/web/src/foundation/tokens-components.css",
            &lines
        )
        .is_empty()
    );
}

#[test]
fn font_sizes_off_the_type_scale_are_rejected_in_any_unit() {
    let lines = [
        ".kxed-markdown-body code {",
        "  font-size: 0.85em;",
        "  font-size: 0.875rem;",
        "  font-size: 12px;",
        "  font-size: calc(var(--kxed-font-size-sm) * 0.9);",
        "  font-size: var(--kxed-font-size-2xl);",
        "  font-size: var(--kxed-rating-half-size);",
        "  font-size: 0;",
        "  min-width: 1.5em;",
        "}",
    ];
    assert_eq!(flagged(COMPONENT, &lines), ["2", "3", "4", "5", "9"]);
    assert!(css_tokens::has_size_literal("0.7em"));
    assert!(!css_tokens::has_size_literal("var(--kxed-font-size-h1)"));
}

#[test]
fn em_sizes_and_literal_rem_spacing_are_rejected_even_on_the_ladder() {
    let lines = [
        ".kxed-kbd {",
        "  min-width: 1.5em;",
        "  height: 1.1em;",
        "  width: calc(100% - 1em);",
        "  top: 0.25rem;",
        "  inset-inline-end: -0.75rem;",
        "  margin: 0 0 1rem;",
        "  padding: 0;",
        "  width: 0em;",
        "  height: var(--kxed-icon-size-md);",
        "}",
    ];
    assert_eq!(flagged(COMPONENT, &lines), ["2", "3", "4", "5", "6", "7"]);
    assert!(css_tokens::has_em_literal("-.5em"));
    assert!(!css_tokens::has_em_literal("1rem item var(--kxed-gap-2em)"));
}

#[test]
fn literal_rem_and_em_offsets_are_rejected_while_percent_px_and_tokens_pass() {
    let lines = [
        ".kxed-pagination-icon {",
        "  transform: translateX(0.1rem) rotate(45deg);",
        "  transform: translateX(-0.1rem) rotate(-135deg);",
        "  vertical-align: -0.15rem;",
        "  translate: 0.5em 0;",
        "  transform: translateY(0.25rem);",
        "  translate: -50% 0;",
        "  transform: translateY(-50%);",
        "  transform: translateY(1px);",
        "  vertical-align: middle;",
        "  transform: translate(var(--kxed-chevron-nudge), -50%) rotate(45deg);",
        "  transform: translateX(calc(-1 * var(--kxed-chevron-nudge)));",
        "  vertical-align: var(--kxed-inline-icon-baseline);",
        "  transform-origin: 0.5rem 0.5rem;",
        "  transform: translateX(0rem);",
        "}",
    ];
    assert_eq!(flagged(COMPONENT, &lines), ["2", "3", "4", "5", "6"]);
}

#[test]
fn token_sources_vendor_files_and_other_trees_are_out_of_scope() {
    let lines = [
        "  min-height: 2.125rem;",
        "@keyframes kxed-fade {",
        "  color: #fff;",
    ];
    for path in [
        "crates/livecell/web/src/foundation/tokens.css",
        "crates/livecell/web/src/foundation/tokens-components.css",
        "crates/livecell/web/src/foundation/motion.css",
        "crates/livecell/assets/menu.css",
        "crates/livecell/assets/vendor/upstream.css",
        "crates/livecell/tests/fixtures/plugin.css",
        "examples/livecell-custom-field/README.md",
        "crates/livecell/src/sdui/table/render/head.rs",
    ] {
        assert!(flagged(path, &lines).is_empty(), "{path}");
    }
    assert_eq!(
        flagged("crates/livecell/web/src/shell/admin/admin.css", &lines),
        ["1", "2", "3"]
    );
}

#[test]
fn example_css_uses_the_same_token_contract() {
    let violations = ["  gap: 0.5rem;", "  color: #fff;", "@keyframes demo {"];
    assert_eq!(
        flagged(
            "examples/livecell-custom-field/assets/rating.css",
            &violations
        ),
        ["1", "2", "3"]
    );
    assert_eq!(
        flagged("examples/fly-tenant/assets/theme.css", &violations),
        ["1", "2", "3"]
    );
    assert!(flagged("examples/livecell-demo/README.md", &violations).is_empty());
    assert!(flagged("examples/demo/assets/theme.css", &violations).is_empty());
}

#[test]
fn literal_scanners_read_signs_units_and_word_boundaries() {
    assert_eq!(
        css_tokens::rem_literals("calc(100% - 1.25rem) -0.5rem .75rem"),
        [1.25, -0.5, 0.75]
    );
    assert!(css_tokens::rem_literals("var(--kxed-space-4) 1em 2remx").is_empty());
    assert!(css_tokens::has_time_literal("opacity .15s ease"));
    assert!(css_tokens::has_time_literal("spin 700ms linear"));
    assert!(!css_tokens::has_time_literal(
        "width 0s var(--kxed-delay-busy), steps(4) 0ms"
    ));
    assert!(!css_tokens::has_time_literal("var(--kxed-loop-2s) h2s"));
    assert!(css_tokens::has_hex_color("0 0 0 1px #1971C2"));
    assert!(!css_tokens::has_hex_color("url(#fade-mask) #12345"));
    let mut in_comment = false;
    assert_eq!(
        css_tokens::strip_comments("a /* b */ c /* d", &mut in_comment),
        "a  c "
    );
    assert!(in_comment);
    assert_eq!(
        css_tokens::strip_comments("still */ e", &mut in_comment),
        " e"
    );
    assert!(!in_comment);
}
