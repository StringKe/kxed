use crate::code_shape::css_layers;
use crate::support;
use std::path::Path;

const COMPONENT: &str = "crates/livecell/web/src/components/menu/menu.css";
const RESET: &str = "crates/livecell/web/src/foundation/livecell.css";
const ORDER: &str = "@layer foundation, components, patterns, shell;";

fn flagged(path: &str, lines: &[&str]) -> Vec<String> {
    css_layers::failures(Path::new(path), lines)
        .iter()
        .map(|failure| failure.split(':').nth(1).unwrap().to_owned())
        .collect()
}

#[test]
fn rules_inside_the_four_layers_pass() {
    let lines = [
        ORDER,
        "/* .kxed-a { color: red; } */",
        "@layer components {",
        ".kxed-menu { color: red; }",
        "@media (width < 36rem) {",
        "  .kxed-menu { display: none }",
        "}",
        "@keyframes kxed-fade { to { opacity: 0; } }",
        "}",
        "@layer shell { .kxed-menu { color: blue; } }",
    ];
    assert!(flagged(COMPONENT, &lines).is_empty());
}

#[test]
fn a_missing_late_or_different_order_statement_is_rejected() {
    let body = "@layer components { .a { color: red; } }";
    assert_eq!(flagged(COMPONENT, &[body]), ["1"]);
    assert_eq!(flagged(COMPONENT, &["/* 菜单。 */", ORDER, body]), ["1"]);
    assert_eq!(
        flagged(
            COMPONENT,
            &["@layer components, foundation, patterns, shell;", body]
        ),
        ["1", "1"]
    );
    assert_eq!(flagged(COMPONENT, &[]), ["1"]);
}

#[test]
fn rules_outside_the_layers_are_rejected_at_their_first_line() {
    let lines = [
        ORDER,
        "@layer components {",
        ".a { color: red; }",
        "}",
        ".b,",
        ".c { color: red; }",
        "@media (width < 36rem) {",
        "  .d { color: red; }",
        "}",
        "@property --kxed-x { syntax: \"*\"; inherits: false; }",
        "@layer component { .e { color: red; } }",
        "@layer { .f { color: red; } }",
    ];
    assert_eq!(flagged(COMPONENT, &lines), ["5", "7", "10", "11", "12"]);
}

#[test]
fn registered_exemptions_cover_only_their_own_file_and_rule() {
    let cloak = "[x-cloak] { display: none !important; }";
    assert!(flagged(RESET, &[ORDER, cloak]).is_empty());
    assert_eq!(flagged(COMPONENT, &[ORDER, cloak]), ["2"]);
    assert_eq!(
        flagged(RESET, &[ORDER, cloak, "body { margin: 0; }"]),
        ["3"]
    );
}

#[test]
fn an_exemption_no_rule_uses_is_rejected() {
    let layered = "@layer foundation { [x-cloak] { display: none !important; } }";
    let found = css_layers::failures(Path::new(RESET), &[ORDER, layered]);
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("[x-cloak]"), "{found:?}");
}

/// 登记的文件搬走或删除后不会再被读到，它的例外也就不会报「没用到」。
#[test]
fn registered_files_exist() {
    for (file, _) in css_layers::UNLAYERED {
        assert!(support::workspace_root().join(file).is_file(), "{file}");
    }
}

#[test]
fn the_settings_plugin_stylesheet_is_checked() {
    let path = "crates/plugins/src/settings/fly/flags/features.css";
    assert!(support::workspace_root().join(path).is_file(), "{path}");
    let body = "@layer components { .a { color: red; } }";
    assert_eq!(flagged(path, &[body]), ["1"]);
}

#[test]
fn build_outputs_and_other_trees_are_out_of_scope() {
    for path in [
        "crates/livecell/assets/menu.css",
        "crates/plugins/src/a.css",
        "crates/livecell/web/src/a.ts",
    ] {
        assert!(flagged(path, &[".a { color: red; }"]).is_empty(), "{path}");
    }
}
