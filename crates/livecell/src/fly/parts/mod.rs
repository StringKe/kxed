//! 可自由组合的 Fly 页面积木：`FlyForm`、`PageTabs`、`PageActions`、`FlyTable`。
//! 所有积木均脱离 `ResourceContract`，可按需拼装进自定义页面或供内置 CRUD 页面共享底层实现。

pub mod actions;
pub mod form;
pub mod table;
pub mod tabs;
#[cfg(test)]
mod tests;

pub use actions::{
    PageActionOutcome, PageActionPhase, PageActions, PendingPageAction, ValidatedPageAction,
};
pub use form::{
    DraftVersion, FlyForm, FlyFormOutcome, FlyFormRender, FlyFormSubmitRejection, FormConfirm,
    PendingSaveConfirm, ACTION_FORM_RELOAD, ACTION_FORM_SAVE, ACTION_SAVE_CANCEL_CONFIRM,
    ACTION_SAVE_CONFIRM,
};
pub use table::FlyTable;
pub use tabs::{parse_tab_query, with_tab_query, PageTabItem, PageTabs, ACTION_SELECT_PAGE_TAB};

use serde_json::{Map, Value};

/// 合并多个积木产出的 `schema_state()`：顶层对象按键合并，`$async_options` 与 `$async_filter_options` 深度合并，互不覆盖。
pub fn merge_schema_states(states: impl IntoIterator<Item = Value>) -> Value {
    let mut merged = Map::new();
    for state in states {
        let Value::Object(map) = state else {
            continue;
        };
        for (key, value) in map {
            if matches!(key.as_str(), "$async_options" | "$async_filter_options") {
                if let Value::Object(entries) = value {
                    let slot = merged
                        .entry(key)
                        .or_insert_with(|| Value::Object(Map::new()));
                    if let Value::Object(target) = slot {
                        target.extend(entries);
                        continue;
                    }
                    *slot = Value::Object(entries);
                    continue;
                }
            }
            merged.insert(key, value);
        }
    }
    if merged.is_empty() {
        Value::Null
    } else {
        Value::Object(merged)
    }
}
