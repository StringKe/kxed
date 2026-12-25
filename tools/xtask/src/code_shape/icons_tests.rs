use crate::code_shape::icons;
use std::path::Path;

#[test]
fn rejects_hand_written_svg_outside_allowlist() {
    let lines = [
        "fn render() -> Html {",
        "    Html::dangerously_from_raw(\"<svg viewBox=\\\"0 0 24 24\\\"></svg>\")",
        "}",
        "fn build() -> HtmlElement {",
        "    HtmlElement::new(\"svg\")",
        "}",
    ];
    for path in [
        "crates/livecell/src/sdui/actions/button.rs",
        "examples/full-admin/src/dashboard.rs",
    ] {
        let failures = icons::failures(Path::new(path), &lines);
        let flagged: Vec<_> = failures
            .iter()
            .map(|failure| failure.split(':').nth(1).unwrap())
            .collect();
        assert_eq!(flagged, ["2", "5"], "{path}: {failures:?}");
        assert!(
            failures[0].contains("sdui::icons"),
            "{path}: {:?}",
            failures[0]
        );
    }
}

#[test]
fn allows_svg_in_allowlisted_paths_and_tests() {
    let lines = [
        "let raw = \"<svg viewBox=\\\"0 0 24 24\\\"></svg>\";",
        "let el = HtmlElement::new(\"svg\");",
    ];
    for path in [
        "crates/livecell/src/sdui/icons/mod.rs",
        "crates/livecell/src/sdui/icons/nav.rs",
        "crates/livecell/src/sdui/feedback/illustration.rs",
        "crates/livecell/src/sdui/feedback/empty.rs",
        "crates/livecell/src/sdui/feedback/progress/svg.rs",
        "crates/livecell/src/sdui/feedback/progress/semi_circle.rs",
        "crates/livecell/src/sdui/widgets/svg.rs",
        "crates/livecell/src/sdui/notification/fuzz.rs",
        "examples/full-admin/src/media.rs",
        "crates/livecell/src/sdui/actions/tests/chrome.rs",
        "crates/livecell/src/sdui/notification/tests.rs",
        "crates/livecell/src/sdui/table/column/boolean_tests.rs",
        "examples/full-admin/tests/render.rs",
        "crates/core/src/other.rs",
    ] {
        let failures = icons::failures(Path::new(path), &lines);
        assert!(failures.is_empty(), "{path}: {failures:?}");
    }
}

#[test]
fn rejects_bare_symbol_icons_in_livecell_source() {
    let lines = [
        "let close = Html::text(\"×\");",
        "let next = Html::text(\"›\");",
        "let prev = Html::text(\"‹\");",
        "let add = Html::text(\"+\");",
        "let overflow = Html::text(&format!(\"+{}\", count));",
        "let step = Html::text(&(index + 1).to_string());",
        "// Html::text(\"×\") in a comment is ignored",
    ];
    let failures = icons::failures(
        Path::new("crates/livecell/src/sdui/modal/render.rs"),
        &lines,
    );
    let flagged: Vec<_> = failures
        .iter()
        .map(|failure| failure.split(':').nth(1).unwrap())
        .collect();
    assert_eq!(flagged, ["1", "2", "3", "4"], "{failures:?}");
    for failure in &failures {
        assert!(failure.contains("sdui::icons"), "{failure}");
    }
}

#[test]
fn bare_symbol_rule_still_applies_to_svg_allowlisted_livecell_files_and_skips_tests_and_examples() {
    let lines = ["let close = Html::text(\"×\");"];
    assert_eq!(
        icons::failures(
            Path::new("crates/livecell/src/sdui/feedback/empty.rs"),
            &lines
        )
        .len(),
        1
    );
    for path in [
        "crates/livecell/src/sdui/modal/tests.rs",
        "crates/livecell/src/sdui/modal/render_tests.rs",
        "examples/full-admin/src/dashboard.rs",
    ] {
        assert!(
            icons::failures(Path::new(path), &lines).is_empty(),
            "{path}"
        );
    }
}

#[test]
fn ignores_svg_and_bare_symbols_in_line_comments_and_non_rust_files() {
    let lines = [
        "// Use sdui::icons instead of <svg> or HtmlElement::new(\"svg\")",
        "/// Never write Html::text(\"×\") here",
    ];
    assert!(
        icons::failures(
            Path::new("crates/livecell/src/sdui/actions/button.rs"),
            &lines
        )
        .is_empty()
    );
    assert!(
        icons::failures(
            Path::new("examples/full-admin/assets/missing.svg"),
            &["<svg viewBox=\"0 0 10 10\"></svg>"]
        )
        .is_empty()
    );
}

#[test]
fn skips_only_the_test_item_between_production_icons() {
    let path = Path::new("crates/livecell/src/sdui/actions/button.rs");
    for item in [
        "use crate::fixture;",
        "mod tests {}",
        "mod tests {\n    const S: &str = \"<svg>\";\n}",
        "#[allow(dead_code)]\nmod tests {\n    const S: &str = \"<svg>{\";\n}",
        "fn sample() {\n    Html::text(\"+\");\n}",
    ] {
        let source = format!(
            "const A: &str = \"<svg/>\";\n#[cfg(test)]\n{item}\nconst B: &str = \"<svg/>\";"
        );
        let lines: Vec<_> = source.lines().collect();
        let failures = icons::failures(path, &lines);
        assert_eq!(failures.len(), 2, "{item}: {failures:?}");
        assert!(failures[0].contains(":1:"));
        assert!(failures[1].contains(&format!(":{}:", lines.len())));
    }
}

#[test]
fn notification_illustration_is_allowed_only_in_its_own_file() {
    let illustration = Path::new("crates/livecell/src/notification.rs");
    let other = Path::new("crates/livecell/src/sdui/actions/button.rs");
    for line in ["let image = \"<svg/>\";", "HtmlElement::new(\"svg\");"] {
        assert!(icons::failures(illustration, &[line]).is_empty());
        assert_eq!(icons::failures(other, &[line]).len(), 1);
    }
    assert_eq!(
        icons::failures(illustration, &["Html::text(\"+\");"]).len(),
        1
    );
}

#[test]
fn ignores_inline_test_svg_in_an_ordinary_file() {
    for line in [
        "const IMAGE: &str = \"<svg/>\";",
        "fn icon() { HtmlElement::new(\"svg\"); }",
    ] {
        let lines = ["#[cfg(test)]", "mod tests {", line, "}"];
        assert!(
            icons::failures(
                Path::new("crates/livecell/src/sdui/actions/button.rs"),
                &lines
            )
            .is_empty()
        );
    }
}
