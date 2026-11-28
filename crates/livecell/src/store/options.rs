//! 整组选项控件（CheckboxList、ToggleButtons 多选、原生多选 Select）的 `field:` 整值写入。
//! 浏览器收集的是渲染出的选项里勾了哪些，只对这些选项取值是绝对值；合并视图里不在选项内的取值页面上没有控件，写入保留它们。
//! 规则见 plugins/livecell/engine/docs/LIVECELL.md 7.2。

use super::collection::scalar_text;
use super::get_path;
use super::merge::{base_at, merged_array, CollectionBase};
use super::reference::{self, contains_marker};
use serde_json::Value;

/// 字段 `path` 按整组选项渲染且写入值是不含引用的数组时，返回按应用时合并视图重算的整组取值：选项内的取值换成勾选的那些，选项外的原样保留。
/// 来自组件 state 的选项外取值写成指纹引用，页面没有渲染它们。
pub(super) fn replace(
    store: &Value,
    path: &str,
    value: &Value,
    base: &CollectionBase<'_>,
) -> Option<Value> {
    let domain = base.options(path)?;
    let checked = value.as_array().filter(|_| !contains_marker(value))?;
    let offered = |item: &Value| {
        scalar_text(item).is_some_and(|text| {
            domain
                .iter()
                .any(|option| scalar_text(option).as_deref() == Some(text.as_str()))
        })
    };
    let picked = |item: &Value| checked.iter().any(|value| same(value, item));
    let mut next = Vec::new();
    for (item, raw) in current(store, path, base) {
        if !offered(&item) {
            next.push(raw);
        } else if picked(&item) {
            next.push(item);
        }
    }
    for value in checked {
        if !next.iter().any(|item| same(value, item)) {
            next.push(value.clone());
        }
    }
    Some(Value::Array(next))
}

/// 合并视图数组的每个条目与它在 store 里应有的原始形态：store 数组绑得上时就是 store 元素；否则合并视图就是组件 state 里的数组，按它写引用。
pub(super) fn current(store: &Value, path: &str, base: &CollectionBase<'_>) -> Vec<(Value, Value)> {
    let merged = merged_array(base.state(), store, path).unwrap_or_default();
    let stored = get_path(store, path)
        .and_then(Value::as_array)
        .filter(|items| {
            let segments: Vec<&str> = path.split('.').collect();
            let state = base_at(base.state(), store, &segments).and_then(Value::as_array);
            reference::bind(state.map_or(&[][..], Vec::as_slice), items).is_some()
        });
    let raw = match stored {
        Some(items) => items.clone(),
        None => reference::opaque(&merged),
    };
    merged.into_iter().zip(raw).collect()
}

fn same(left: &Value, right: &Value) -> bool {
    match (scalar_text(left), scalar_text(right)) {
        (Some(left), Some(right)) => left == right,
        _ => left == right,
    }
}
