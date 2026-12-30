//! `Select::remote` 与 `Select::remote_options` 的远程选项加载：procedure 与闭包模式共用 `<name>:options` 缓存。

use super::SelectOption;
use crate::sdui::schema::{Closure, ClosureCtx, Field, FieldHookError, resolve_sibling};
use crate::sdui::{LiveError, LiveResult, Procedures, Viewer};
use crate::store::get_path;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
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

pub(crate) const OPTIONS: &str = ":options";
pub(crate) const MORE: &str = ":options_more";
/// 已选值的文字：选中项不在当前这一页时，触发器与标签靠它显示名称。
pub(crate) const SEEN: &str = ":options_seen";

pub(crate) fn options_key(name: &str) -> String {
    format!("{name}{OPTIONS}")
}

pub(crate) fn more_key(name: &str) -> String {
    format!("{name}{MORE}")
}

/// 表单下拉与列表筛选的 `remote_options` 共用同一种取数闭包。
pub(crate) fn loader<F, Fut, E>(load: F) -> RemoteOptionsLoader
where
    F: Fn(RemoteOptionsQuery) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<RemoteOptionsPage, E>> + Send + 'static,
    E: Into<FieldHookError>,
{
    Arc::new(move |query| {
        let page = load(query);
        Box::pin(async move { page.await.map_err(Into::into) })
    })
}

/// 事件取回的结果优先，还没有搜索或翻页时用页面打开时取的第一页。
fn state<'a>(name: &str, suffix: &str, ctx: &ClosureCtx<'a>) -> Option<&'a Value> {
    let stored = ctx.get(&format!("{name}{suffix}"));
    #[cfg(feature = "fly")]
    let stored = stored.or_else(|| super::select::async_options::cached(name, suffix, ctx));
    stored
}

/// 缓存里的一组 `{ value, label }`。
pub(crate) fn labelled(items: Option<&Value>) -> impl Iterator<Item = (String, String)> + '_ {
    items
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| Some((text(item.get("value")?)?, text(item.get("label")?)?)))
}

pub(crate) fn loaded(name: &str, ctx: &ClosureCtx<'_>) -> Vec<SelectOption> {
    labelled(state(name, OPTIONS, ctx))
        .map(|(value, label)| SelectOption::new(value, label))
        .collect()
}

/// 已取回的选项按 `(value, label)` 给出，各控件再换成自己的选项类型；`name` 取字段名的求值结果。
pub(crate) fn pairs(name: &Closure<String>, ctx: &ClosureCtx<'_>) -> Vec<(String, String)> {
    labelled(state(&name.get(ctx), OPTIONS, ctx)).collect()
}

pub(crate) fn has_more(name: &str, ctx: &ClosureCtx<'_>) -> bool {
    state(name, MORE, ctx)
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// 已选值里不在 `options` 中的部分，按选中顺序给出；没有见过名称的用原值。
pub(crate) fn unlisted(
    name: &str,
    selected: &[String],
    options: &[SelectOption],
    ctx: &ClosureCtx<'_>,
) -> Vec<SelectOption> {
    let seen: Vec<_> = labelled(state(name, SEEN, ctx)).collect();
    let listed: BTreeSet<String> = options.iter().map(|option| option.value.get(ctx)).collect();
    selected
        .iter()
        .filter(|value| !value.is_empty() && !listed.contains(*value))
        .map(|value| {
            let label = seen
                .iter()
                .find(|(known, _)| known == value)
                .map_or(value, |(_, label)| label);
            SelectOption::new(value.clone(), label.clone())
        })
        .collect()
}

/// 空串是「没选」，不进已选值。
pub(crate) fn selected_values(values: &Value) -> Vec<String> {
    let mut values: Vec<String> = match values {
        Value::Array(items) => items.iter().filter_map(text).collect(),
        other => text(other).into_iter().collect(),
    };
    values.retain(|value| !value.is_empty());
    values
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

/// 按字段声明的来源取一页：闭包直接调用，过程名经 `procedures` 调用。页面打开、搜索、翻页与联动重取都走这里。
pub(crate) async fn fetch_page(
    field: &Field,
    query: RemoteOptionsQuery,
    procedures: LiveResult<Procedures<'_>>,
    ctx: &ClosureCtx<'_>,
) -> Result<(Vec<Value>, bool), FieldHookError> {
    if let Some(loader) = &field.remote_options_loader {
        let loaded = loader(query).await?;
        return Ok((
            serialize_remote_options(&loaded.options, ctx),
            loaded.has_more,
        ));
    }
    let Some(procedure) = field.options_procedure else {
        return Ok((Vec::new(), false));
    };
    let context = dependency_context(
        &field.reactivity.depends_on,
        query.row_scope.as_deref(),
        &query.form_state,
    );
    let page = fetch(
        procedures?,
        procedure,
        &query.search,
        query.page,
        json!(query.selected),
        context,
    )
    .await?;
    Ok(page)
}

pub(crate) fn dependency_context(
    deps: &[String],
    row_scope: Option<&str>,
    state: &Value,
) -> Option<Map<String, Value>> {
    if deps.is_empty() {
        return None;
    }
    let mut map = Map::new();
    for dep in deps {
        let path = resolve_dep_path(dep, row_scope);
        let key = dep.strip_prefix('/').unwrap_or(dep).to_owned();
        let val = get_path(state, &path).cloned().unwrap_or(Value::Null);
        map.insert(key, val);
    }
    Some(map)
}

pub(crate) fn resolve_dep_path(dep: &str, row_scope: Option<&str>) -> String {
    if let Some(abs) = dep.strip_prefix('/') {
        abs.to_owned()
    } else {
        resolve_sibling(row_scope, dep)
    }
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
