//! `Select::options_async` 的并发加载与序列化缓存。
//! 页面 `mount` 阶段收集表单中全部声明了 `options_async` 的字段，经 `try_join_all` 并发拉取，
//! 序列化后写入 `FormState` 的 `$async_options` 命名空间，渲染时自动注入对应 `Select`。

use super::SelectOption;
use crate::fly::ResourceError;
use crate::sdui::schema::derived::FieldSet;
use crate::sdui::schema::{ClosureCtx, IntoSchema, Schema};
use crate::sdui::{PageLanguage, RenderOperation, Viewer};
use futures_util::future::try_join_all;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub(crate) const ASYNC_OPTIONS_KEY: &str = "$async_options";

pub type AsyncOptionsLoader = Arc<
    dyn Fn(
            &Viewer,
        )
            -> Pin<Box<dyn Future<Output = Result<Vec<SelectOption>, ResourceError>> + Send>>
        + Send
        + Sync,
>;

/// 收集 `schema` 中所有声明了 `options_async` 的字段并并发加载，返回按字段名索引的 JSON 选项映射。
pub(crate) async fn load_schema_options(
    schema: &Schema,
    viewer: &Viewer,
    page: &impl PageLanguage,
) -> Result<Map<String, Value>, ResourceError> {
    let errors = BTreeMap::new();
    let empty = Value::Object(Map::new());
    let ctx = ClosureCtx::for_render(&errors, &empty, viewer, RenderOperation::Direct, false)
        .with_language(page.locale(), page.catalog());
    let mut fields = FieldSet::default();
    fields.source(schema.clone().into_schema());
    let loaders: Vec<(String, AsyncOptionsLoader)> = fields
        .entries(&ctx)
        .into_iter()
        .filter_map(|entry| Some((entry.name, entry.field.async_options?)))
        .collect();
    if loaders.is_empty() {
        return Ok(Map::new());
    }
    let futures = loaders.into_iter().map(|(name, loader)| {
        let future = loader(viewer);
        async move { Ok::<_, ResourceError>((name, future.await?)) }
    });
    let resolved = try_join_all(futures).await?;
    let mut cache = Map::with_capacity(resolved.len());
    for (name, options) in resolved {
        cache.insert(name, serialize_options(&options, &ctx));
    }
    Ok(cache)
}

pub(crate) fn serialize_options(options: &[SelectOption], ctx: &ClosureCtx<'_>) -> Value {
    let items = options
        .iter()
        .map(|option| {
            let mut item = Map::new();
            item.insert("value".to_string(), json!(option.value.get(ctx)));
            item.insert("label".to_string(), json!(option.label.get(ctx)));
            if let Some(description) = option.description_text(ctx) {
                item.insert("description".to_string(), json!(description));
            }
            if let Some(group) = option.group_name(ctx) {
                item.insert("group".to_string(), json!(group));
            }
            if option.disabled.get(ctx) {
                item.insert("disabled".to_string(), Value::Bool(true));
            }
            Value::Object(item)
        })
        .collect();
    Value::Array(items)
}

pub(crate) fn loaded(name: &str, ctx: &ClosureCtx<'_>) -> Vec<SelectOption> {
    let Some(Value::Object(cache)) = ctx.get(ASYNC_OPTIONS_KEY) else {
        return Vec::new();
    };
    let Some(Value::Array(items)) = cache.get(name) else {
        return Vec::new();
    };
    items.iter().filter_map(deserialize_option).collect()
}

fn deserialize_option(item: &Value) -> Option<SelectOption> {
    let value = item.get("value")?.as_str()?.to_string();
    let label = item.get("label")?.as_str()?.to_string();
    let mut option = SelectOption::new(value, label);
    if let Some(description) = item.get("description").and_then(Value::as_str) {
        option = option.description(description.to_string());
    }
    if let Some(group) = item.get("group").and_then(Value::as_str) {
        option = option.group(group.to_string());
    }
    if item
        .get("disabled")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        option = option.disabled();
    }
    Some(option)
}
