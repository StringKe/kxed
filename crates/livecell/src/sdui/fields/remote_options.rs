//! `Select::remote` 的选项：query 的 input 是 `{search, page, values}`，输出 `Collection`，每项带 `value` 与 `label`。
//! 取回的一页写进组件 state 的 `<name>:options`，是否还有下一页写进 `<name>:options_more`。

use super::SelectOption;
use crate::sdui::schema::{Closure, ClosureCtx};
use crate::sdui::{LiveError, LiveResult, Procedures};
use serde_json::{json, Value};

pub(crate) fn options_key(name: &str) -> String {
    format!("{name}:options")
}

pub(crate) fn more_key(name: &str) -> String {
    format!("{name}:options_more")
}

pub(crate) fn loaded(name: &str, ctx: &ClosureCtx<'_>) -> Vec<SelectOption> {
    let Some(Value::Array(items)) = ctx.get(&options_key(name)) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            Some(SelectOption::new(
                text(item.get("value")?)?,
                text(item.get("label")?)?,
            ))
        })
        .collect()
}

/// 已取回的选项按 `(value, label)` 给出，各控件再换成自己的选项类型；`name` 取字段名的求值结果。
pub(crate) fn pairs(name: &Closure<String>, ctx: &ClosureCtx<'_>) -> Vec<(String, String)> {
    let Some(Value::Array(items)) = ctx.get(&options_key(&name.get(ctx))) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| Some((text(item.get("value")?)?, text(item.get("label")?)?)))
        .collect()
}

pub(crate) fn has_more(name: &str, ctx: &ClosureCtx<'_>) -> bool {
    ctx.get(&more_key(name))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// 取一页选项。`page` 从 1 起算，`values` 是当前选中值，query 据此一并返回已选项的标签。
pub(crate) async fn fetch(
    procedures: Procedures<'_>,
    procedure: &'static str,
    search: &str,
    page: u64,
    values: Value,
) -> LiveResult<(Vec<Value>, bool)> {
    let values: Vec<String> = match &values {
        Value::Array(items) => items.iter().filter_map(text).collect(),
        other => text(other).into_iter().collect(),
    };
    let input = json!({"search": search, "page": page, "values": values});
    let output = procedures.call(procedure, input).await?;
    let malformed = || {
        LiveError::internal(format!(
            "options query `{procedure}` did not return a Collection of value and label"
        ))
    };
    let items = output
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(malformed)?;
    let options = items
        .iter()
        .map(|item| {
            match (
                item.get("value").and_then(text),
                item.get("label").and_then(text),
            ) {
                (Some(value), Some(label)) => Ok(json!({"value": value, "label": label})),
                _ => Err(malformed()),
            }
        })
        .collect::<LiveResult<Vec<_>>>()?;
    let meta = output.get("meta").unwrap_or(&Value::Null);
    let more = meta
        .get("has_more")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| {
            let last = meta
                .get("last_page")
                .and_then(Value::as_u64)
                .unwrap_or(page);
            page < last
        });
    Ok((options, more))
}

fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}
