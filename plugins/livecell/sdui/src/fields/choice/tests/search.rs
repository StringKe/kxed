//! 可搜索选项控件的搜索框按字段称呼命名，placeholder 不算可访问名称。

use super::render;
use crate::{CheckboxList, CheckboxOption, Select, SelectOption};
use kxed_livecell::lint::{page_warnings, PageRule};
use serde_json::json;

#[test]
fn search_boxes_of_select_and_checkbox_list_are_named_after_the_field() {
    let select = render(
        json!({}),
        Select::make("status")
            .label("Status")
            .options([SelectOption::new("open", "Open")])
            .searchable(),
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
    for html in [select, checkboxes] {
        let unnamed: Vec<_> = page_warnings(&html)
            .into_iter()
            .filter(|warning| warning.rule == PageRule::UnlabeledControl)
            .collect();
        assert!(unnamed.is_empty(), "{unnamed:?}\n{html}");
    }
}
