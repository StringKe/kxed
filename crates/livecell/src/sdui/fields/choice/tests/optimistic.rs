//! 可搜索 Select 的本地先行合同：选项带显示文字，触发器的文字落在 selected-label 元素里。

use super::{render, strip_kx_anchors};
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
    let html = strip_kx_anchors(&render(json!({"status": "open"}), status()));
    assert!(html.contains("data-livecell-label=\"Done\""), "{html}");
    assert!(html.contains("data-livecell-label=\"Open\""), "{html}");
    // 触发器就是搜索输入框：已选项标签写在 placeholder 上，输入框的值留给搜索词，浮层里不再有第二个搜索框。
    let input = trigger_input(&html);
    assert!(input.contains("role=\"combobox\""), "{input}");
    assert!(input.contains("placeholder=\"Open\""), "{input}");
    assert!(input.contains("data-kxed-has-value"), "{input}");
    assert!(input.contains("x-model=\"search\""), "{input}");
    assert_eq!(html.matches("x-model=\"search\"").count(), 1, "{html}");
    assert!(
        html.contains("data-livecell-invalid-for=\"status\""),
        "{html}"
    );
}

#[test]
fn an_empty_single_select_shows_the_placeholder_on_the_trigger_input() {
    let html = strip_kx_anchors(&render(json!({}), status()));
    let input = trigger_input(&html);
    assert!(input.contains("placeholder=\"Pick one\""), "{input}");
    assert!(!input.contains("data-kxed-has-value"), "{input}");
    assert!(
        html.contains("data-kxed-placeholder=\"Pick one\""),
        "{html}"
    );
}

fn trigger_input(html: &str) -> &str {
    let start = html
        .find("<input class=\"kxed-options-search kxed-select-search-input\"")
        .unwrap_or_else(|| panic!("trigger input: {html}"));
    let end = html[start..].find('>').map_or(html.len(), |at| start + at);
    &html[start..end]
}

#[test]
fn a_multiple_select_labels_its_options_but_has_no_trigger_text_to_replace() {
    let html = render(json!({"status": ["open"]}), status().multiple());
    assert!(html.contains("data-livecell-label=\"Done\""), "{html}");
    assert!(!html.contains("data-livecell-selected-label"), "{html}");
}
