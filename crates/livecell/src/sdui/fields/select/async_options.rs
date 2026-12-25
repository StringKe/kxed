//! `Select::options_async` 的并发加载与序列化缓存。
//! 页面 `mount` 阶段收集表单中全部声明了 `options_async` 的字段，经 `try_join_all` 并发拉取，
//! 序列化后写入 `FormState` 的 `$async_options` 命名空间，渲染时自动注入对应 `Select`。

use super::SelectOption;
use crate::fly::ResourceError;
use crate::sdui::schema::derived::FieldSet;
use crate::sdui::schema::nested::{Collector, NestedField};
use crate::sdui::schema::{ClosureCtx, IntoSchema, Schema};
use crate::sdui::{PageLanguage, RenderOperation, Viewer};
use futures_util::future::try_join_all;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, PoisonError};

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
/// `namespace` 是字段所在的 `$` 命名空间（例如仪表盘筛选）：`$` 开头的名字默认视为框架内部项不参与收集，传入后该命名空间下的字段照常收集。
pub(crate) async fn load_schema_options(
    schema: &Schema,
    namespace: Option<&'static str>,
    viewer: &Viewer,
    page: &impl PageLanguage,
) -> Result<Map<String, Value>, ResourceError> {
    let errors = BTreeMap::new();
    let empty = Value::Object(Map::new());
    let ctx = ClosureCtx::for_render(&errors, &empty, viewer, RenderOperation::Direct, false)
        .with_language(page.locale(), page.catalog());
    let mut fields = FieldSet::default();
    fields.source(schema.clone().into_schema());
    fields.include_hidden_containers();
    if let Some(namespace) = namespace {
        fields.keep_namespace(namespace);
    }
    let loaders = collect_loaders(fields.entries(&ctx), &ctx);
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
            if option.exclusive {
                item.insert("exclusive".to_string(), Value::Bool(true));
            }
            Value::Object(item)
        })
        .collect();
    Value::Array(items)
}

pub(crate) fn loaded(name: &str, ctx: &ClosureCtx<'_>) -> Vec<SelectOption> {
    let Some(Value::Object(cache)) = ctx.get("").and_then(|root| root.get(ASYNC_OPTIONS_KEY))
    else {
        return Vec::new();
    };
    let items = cache.get(name).or_else(|| {
        let template = normalize_repeater_key(name);
        (template != name)
            .then(|| cache.get(template.as_str()))
            .flatten()
    });
    let Some(Value::Array(items)) = items else {
        return Vec::new();
    };
    items.iter().filter_map(deserialize_option).collect()
}

fn collect_loaders(
    initial: Vec<NestedField>,
    ctx: &ClosureCtx<'_>,
) -> Vec<(String, AsyncOptionsLoader)> {
    let mut queue: Vec<NestedField> = initial;
    let mut seen_templates = BTreeSet::new();
    let mut seen_loaders = BTreeSet::new();
    let mut loaders = Vec::new();
    let mut idx = 0;
    while idx < queue.len() {
        let name = queue[idx].name.clone();
        let scope = queue[idx].scope.clone();
        let async_loader = queue[idx].field.async_options.clone();
        let template = queue[idx].field.template_nested.clone();
        idx += 1;
        if let Some(loader) = async_loader {
            if seen_loaders.insert(name.clone()) {
                loaders.push((name.clone(), loader));
            }
        }
        if let Some(template_render) = template {
            if seen_templates.insert(name) {
                let collector = Collector::default();
                let scoped = if scope.is_empty() {
                    *ctx
                } else {
                    ctx.for_scope(&scope)
                };
                let scope_ctx = scoped.collecting_all_into(&collector);
                template_render(&scope_ctx);
                let nested = collector
                    .into_inner()
                    .unwrap_or_else(PoisonError::into_inner);
                queue.extend(nested);
            }
        }
    }
    loaders
}

/// 把 `items.0.game_id` / `tags.2` 这类含数组下标的路径归一为 `items.*.game_id` / `tags.*`，匹配模板预加载缓存。
fn normalize_repeater_key(name: &str) -> String {
    name.split('.')
        .map(|segment| {
            if !segment.is_empty() && segment.bytes().all(|b| b.is_ascii_digit()) {
                "*"
            } else {
                segment
            }
        })
        .collect::<Vec<_>>()
        .join(".")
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
    if item.get("exclusive").and_then(Value::as_bool) == Some(true) {
        option = option.exclusive();
    }
    Some(option)
}
