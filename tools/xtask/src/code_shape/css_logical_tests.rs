use crate::code_shape::css_logical;
use std::path::Path;

const COMPONENT: &str = "crates/livecell/web/src/components/menu/menu.css";

fn count(path: &str, line: &str) -> usize {
    css_logical::failures(Path::new(path), &[line]).len()
}

#[test]
fn physical_margins_paddings_alignment_float_and_clear_are_rejected() {
    for line in [
        "  margin-left: 4px;",
        "  margin-right: var(--kxed-space-1);",
        "  padding-left: 0;",
        "  padding-right: 0 !important;",
        "  text-align: left;",
        "  text-align: RIGHT;",
        "  float: left;",
        "  float: right;",
        "  clear: left;",
        "  clear: right;",
        ".a { margin-left: 0; padding-right: 0 }",
    ] {
        assert!(count(COMPONENT, line) >= 1, "{line}");
    }
    assert_eq!(
        count(COMPONENT, ".a { margin-left: 0; padding-right: 0 }"),
        2
    );
}

#[test]
fn logical_properties_and_centered_text_pass() {
    for line in [
        "  margin-inline-start: 4px;",
        "  padding-inline: 0 var(--kxed-space-1);",
        "  text-align: start;",
        "  text-align: end;",
        "  text-align: center;",
        "  float: inline-start;",
        "  float: none;",
        "  clear: both;",
        "  left: 50%;",
        "  border-right: 1px solid red;",
    ] {
        assert_eq!(count(COMPONENT, line), 0, "{line}");
    }
}

#[test]
fn a_value_on_the_next_line_belongs_to_its_property() {
    let lines = [
        ".a {",
        "  text-align:",
        "    left;",
        "  margin-left:",
        "    0;",
    ];
    let found = css_logical::failures(Path::new(COMPONENT), &lines);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].starts_with(&format!("{COMPONENT}:2:")));
    assert!(found[1].starts_with(&format!("{COMPONENT}:4:")));
}

#[test]
fn comments_selectors_and_variable_names_are_ignored() {
    let lines = [
        "/* margin-left: 0; text-align: left; */",
        ".a { /* padding-right: 0; */ color: red }",
        "  margin: var(--x-left) var(--x-right);",
        "  background: linear-gradient(to left, red, blue);",
        ".kxed-left:hover, .kxed-right:focus { color: red }",
    ];
    assert!(css_logical::failures(Path::new(COMPONENT), &lines).is_empty());
}

#[test]
fn build_outputs_and_other_scopes_are_ignored() {
    for path in [
        "crates/livecell/assets/menu.css",
        "crates/livecell/assets/vendor/a.css",
        "crates/plugins/src/a.css",
        "crates/livecell/web/src/scripts/a.js",
    ] {
        assert_eq!(count(path, "margin-left: 0;"), 0, "{path}");
    }
}
