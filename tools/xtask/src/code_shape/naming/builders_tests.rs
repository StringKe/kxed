use super::file_failures;
use std::path::Path;

#[test]
fn generated_and_explicit_setters_have_the_same_naming_checks_and_line_numbers() {
    let path = Path::new("crates/livecell/src/sdui/panel.rs");
    let declarations = [
        "impl Panel {",
        "    pub fn title(self, value: String) -> Self { self }",
        "    value_builders! {",
        "        /// 备用标题。",
        "        #[must_use]",
        "        with_title(value: impl Into<String>) => title = Some(value.into());",
        "        show_tabs() => tabs = true;",
        "        enabled(value: bool) => enabled = value;",
        "    }",
        "    closure_builders! {",
        "        autofocus(value: bool) => Some;",
        "        disabled_if(condition: bool);",
        "    }",
        "}",
    ];
    let mut explicit = declarations;
    explicit[5] = "    pub fn with_title(mut self, value: impl Into<String>) -> Self { self }";
    explicit[6] = "    pub fn show_tabs(mut self) -> Self { self }";
    explicit[7] = "    pub fn enabled(mut self, value: bool) -> Self { self }";
    explicit[10] = "    pub fn autofocus(mut self, value: impl IntoClosure<bool>) -> Self { self }";
    explicit[11] =
        "    pub fn disabled_if(mut self, condition: impl IntoClosure<bool>) -> Self { self }";
    let expected = file_failures(path, &explicit);
    for name in ["with_title", "show_tabs", "enabled", "autofocus"] {
        assert!(
            expected.iter().any(|issue| issue.contains(name)),
            "{name}: {expected:?}"
        );
    }
    assert_eq!(file_failures(path, &declarations), expected);
}

#[test]
fn nested_argument_types_and_lines_after_the_block_do_not_invent_setters() {
    let lines = [
        "impl Panel {",
        "    value_builders!{",
        "        title(value: impl Into<String>) => title = Some(value.into());",
        "    }",
        "    closure_builders! {",
        "        options(items: Vec<(String, u64)>) => Some;",
        "        // wrap_items(items: bool);",
        "    }",
        "    fn build() {",
        "        wrap_items(false);",
        "    }",
        "}",
    ];
    let methods = super::builders::signatures(&lines);
    assert_eq!(methods.len(), 2);
    assert!(
        methods[1]
            .1
            .contains("items: impl IntoClosure<Vec<(String, u64)>>")
    );
    assert!(file_failures(Path::new("crates/livecell/src/sdui/panel.rs"), &lines).is_empty());
}
