//! `Select::remote` 与 `Select::remote_options` 的远程选项加载：procedure 与闭包模式共用 `<name>:options` 缓存。

use super::SelectOption;
use crate::sdui::schema::{Closure, ClosureCtx, FieldHookError, resolve_sibling};
use crate::sdui::{LiveError, LiveResult, Procedures, Viewer};
use crate::store::get_path;
use serde_json::{Map, Value, json};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// 闭包式远程选项搜索的输入上下文，可同时读取搜索词、分页、已选值与当前表单/同行字段状态。
#[derive(Clone, Debug)]
pub struct RemoteOptionsQuery {
    pub viewer: Viewer,
    pub search: String,
    pub page: u64,
    pub selected: Vec<String>,
    pub field: String,
    pub row_scope: Option<String>,
    pub form_state: Value,
}

impl RemoteOptionsQuery {
    pub fn sibling_path(&self, name: &str) -> String {
        resolve_sibling(self.row_scope.as_deref(), name)
    }

    pub fn get(&self, path: &str) -> Option<&Value> {
        get_path(&self.form_state, path)
    }

    pub fn get_str(&self, path: &str) -> Option<&str> {
        self.get(path).and_then(Value::as_str)
    }

    pub fn get_sibling(&self, name: &str) -> Option<&Value> {
        let path = self.sibling_path(name);
        get_path(&self.form_state, &path)
    }

    pub fn get_sibling_str(&self, name: &str) -> Option<&str> {
        self.get_sibling(name).and_then(Value::as_str)
    }
}

/// 闭包式远程选项搜索的分页返回结果。
#[derive(Clone, Default)]
pub struct RemoteOptionsPage {
    pub options: Vec<SelectOption>,
    pub has_more: bool,
}

impl RemoteOptionsPage {
    pub fn new(options: impl IntoIterator<Item = SelectOption>, has_more: bool) -> Self {
        Self {
            options: options.into_iter().collect(),
            has_more,
        }
    }
}

pub type RemoteOptionsLoader = Arc<
    dyn Fn(
            RemoteOptionsQuery,
        )
            -> Pin<Box<dyn Future<Output = Result<RemoteOptionsPage, FieldHookError>> + Send>>
        + Send
        + Sync,
>;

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

pub(crate) fn selected_values(values: &Value) -> Vec<String> {
    match values {
        Value::Array(items) => items.iter().filter_map(text).collect(),
        other => text(other).into_iter().collect(),
    }
}

pub(crate) fn serialize_remote_options(
    options: &[SelectOption],
    ctx: &ClosureCtx<'_>,
) -> Vec<Value> {
    options
        .iter()
        .map(|option| {
            json!({
                "value": option.value.get(ctx),
                "label": option.label.get(ctx),
            })
        })
        .collect()
}

/// 取一页选项。`page` 从 1 起算，`values` 是当前选中值，`context` 为 `depends_on` 声明的依赖字段快照。
pub(crate) async fn fetch(
    procedures: Procedures<'_>,
    procedure: &'static str,
    search: &str,
    page: u64,
    values: Value,
    context: Option<Map<String, Value>>,
) -> LiveResult<(Vec<Value>, bool)> {
    let values = selected_values(&values);
    let mut payload = Map::new();
    payload.insert("search".to_owned(), json!(search));
    payload.insert("page".to_owned(), json!(page));
    payload.insert("values".to_owned(), json!(values));
    if let Some(context) = context
        && !context.is_empty()
    {
        payload.insert("context".to_owned(), Value::Object(context));
    }
    let output = procedures.call(procedure, Value::Object(payload)).await?;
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
