//! 可搜索 Select 的本地先行合同：选项带显示文字，触发器的文字落在 selected-label 元素里。

use super::render;
use crate::sdui::{Select, SelectOption};
use serde_json::json;

fn status() -> Select {
    Select::make("status")
        .label("Status")
        .placeholder("Pick one")
        .options([
            SelectOption::new("open", "Open"),
            SelectOption::new("done", "Done"),
        ])
        .searchable()
}

#[test]
fn single_select_options_carry_their_label_and_the_trigger_text_is_replaceable() {
    let html = render(json!({"status": "open"}), status());
    assert!(html.contains("data-livecell-label=\"Done\""), "{html}");
    assert!(html.contains("data-livecell-label=\"Open\""), "{html}");
    assert!(
        html.contains("data-livecell-selected-label=\"status\"><!--kx:b:2--><!--kx:t-->Open<!--/kx:t--><!--/kx:b:2--></span>"),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-invalid-for=\"status\""),
        "{html}"
    );
}

#[test]
fn an_empty_single_select_keeps_the_placeholder_inside_the_replaceable_label() {
    let html = render(json!({}), status());
    let label = html
        .split("data-livecell-selected-label=\"status\">")
        .nth(1)
        .expect("selected label element");
    assert!(
        label.starts_with(
            "<!--kx:b:2--><!--kx:t--><span class=\"kxed-tree-select-placeholder\"><!--kx:t-->Pick one<!--/kx:t--></span><!--/kx:t--><!--/kx:b:2--></span>"
        ),
        "{html}"
    );
}

#[test]
fn a_multiple_select_labels_its_options_but_has_no_trigger_text_to_replace() {
    let html = render(json!({"status": ["open"]}), status().multiple());
    assert!(html.contains("data-livecell-label=\"Done\""), "{html}");
    assert!(!html.contains("data-livecell-selected-label"), "{html}");
}
