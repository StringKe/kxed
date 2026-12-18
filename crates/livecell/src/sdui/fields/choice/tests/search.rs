//! 可搜索选项控件浮层里的搜索框按字段称呼命名，placeholder 不算可访问名称；可搜索单选在触发输入框里搜索，没有这个框。

use super::render;
use crate::sdui::{CheckboxList, CheckboxOption, Select, SelectOption};
use serde_json::json;

#[test]
fn search_boxes_of_select_and_checkbox_list_are_named_after_the_field() {
    let select = render(
        json!({}),
        Select::make("status")
            .label("Status")
            .options([SelectOption::new("open", "Open")])
            .searchable()
            .multiple(),
    );
    let checkboxes = render(
        json!({}),
        CheckboxList::make("tags")
            .options([CheckboxOption::new("new", "New")])
            .searchable(),
    );
    assert!(select.contains("aria-label=\"Search Status\""), "{select}");
    assert!(
        checkboxes.contains("aria-label=\"Search Tags\""),
        "{checkboxes}"
    );
}
