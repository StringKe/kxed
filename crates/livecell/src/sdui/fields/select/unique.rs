//! Select 在 Repeater 条目里的行间互斥：把别的条目已选的值取出来，面板里对应选项置灰。

use super::{Select, SelectOption};
use crate::sdui::schema::ClosureCtx;
use serde_json::Value;

impl Select {
    /// 在 Repeater 里使用时，别的条目已选的值在本条的面板里置灰，同一个值不能在两条里选两次。
    pub fn unique_across_items(mut self) -> Self {
        self.unique_across_items = true;
        self
    }
}

/// 别的条目已选、本条没选的值置灰；本条自己的已选值保持可用，否则无法取消。
pub(super) fn disable_taken(
    options: &mut [SelectOption],
    name: &str,
    ctx: &ClosureCtx<'_>,
    selected: &[String],
) {
    let taken = sibling_values(name, ctx);
    for option in options {
        let value = option.value.get(ctx);
        if taken.contains(&value) && !selected.contains(&value) {
            *option = option.clone().disabled();
        }
    }
}

/// `name` 是带条目下标的限定名（`rows.2.game`，一维数组是 `rows.2`）。
/// 从页面根状态按路径读；条目还只是声明值、没进 store 时取不到，此时不互斥。
pub(super) fn sibling_values(name: &str, ctx: &ClosureCtx<'_>) -> Vec<String> {
    let segments: Vec<&str> = name.split('.').collect();
    let Some(at) = segments.iter().rposition(|s| s.parse::<usize>().is_ok()) else {
        return Vec::new();
    };
    let pointer = |head: &[&str]| head.iter().map(|s| format!("/{s}")).collect::<String>();
    ctx.track(&segments[..at].join("."));
    let Some(rows) = ctx
        .peek("")
        .and_then(|root| root.pointer(&pointer(&segments[..at])))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let suffix = pointer(&segments[at + 1..]);
    let mut taken = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        if index.to_string() == segments[at] {
            continue;
        }
        match row.pointer(&suffix) {
            Some(Value::String(value)) if !value.is_empty() => taken.push(value.clone()),
            Some(Value::Array(values)) => {
                taken.extend(values.iter().filter_map(Value::as_str).map(str::to_string));
            }
            _ => {}
        }
    }
    taken
}
