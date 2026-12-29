//! `Select::options_async` / `Select::options_async_with` 的并发加载、事件期按需重拉与序列化缓存。
//! 页面 `mount` 阶段收集表单中全部声明了异步选项的字段，经 `try_join_all` 并发拉取，
//! 序列化后写入 `FormState` 的 `$async_options` 命名空间，渲染时自动注入对应 `Select`。

use super::SelectOption;
use crate::fly::ResourceError;
use crate::sdui::schema::derived::FieldSet;
use crate::sdui::schema::nested::{Collector, NestedField};
use crate::sdui::schema::{ClosureCtx, IntoSchema, Schema, resolve_sibling};
use crate::sdui::{PageLanguage, RenderOperation, Viewer};
use crate::store::get_path;
use futures_util::future::try_join_all;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, PoisonError};

pub(crate) const ASYNC_OPTIONS_KEY: &str = "$async_options";

/// `Select::options_async_with` 的输入上下文：可读取当前操作者、字段路径、行作用域与当前表单状态。
#[derive(Clone, Debug)]
pub struct AsyncOptionsInput {
    pub viewer: Viewer,
    pub field: String,
    pub row_scope: Option<String>,
    pub form_state: Value,
}

impl AsyncOptionsInput {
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

pub type AsyncOptionsLoader = Arc<
    dyn Fn(
            AsyncOptionsInput,
        )
            -> Pin<Box<dyn Future<Output = Result<Vec<SelectOption>, ResourceError>> + Send>>
        + Send
        + Sync,
>;

/// 收集 `schema` 中所有声明了 `options_async` / `options_async_with` 的字段并并发加载。
pub(crate) async fn load_schema_options(
    schema: &Schema,
    namespace: Option<&'static str>,
    viewer: &Viewer,
    page: &impl PageLanguage,
) -> Result<Map<String, Value>, ResourceError> {
    load_filtered_schema_options(
        schema,
        namespace,
        viewer,
        page,
        &Value::Object(Map::new()),
        None,
    )
    .await
}

/// 仅并发加载无状态 `Select::options_async` 字段，可与记录查询和动作授权并行执行。
pub(crate) async fn load_stateless_schema_options(
    schema: &Schema,
    namespace: Option<&'static str>,
    viewer: &Viewer,
    page: &impl PageLanguage,
) -> Result<Map<String, Value>, ResourceError> {
    load_filtered_schema_options(
        schema,
        namespace,
        viewer,
        page,
        &Value::Object(Map::new()),
        Some(false),
    )
    .await
}

/// 仅并发加载依赖表单状态的 `Select::options_async_with` 字段（在表单初值就绪后调用）。
pub(crate) async fn load_stateful_schema_options(
    schema: &Schema,
    namespace: Option<&'static str>,
    viewer: &Viewer,
    page: &impl PageLanguage,
    form_state: &Value,
) -> Result<Map<String, Value>, ResourceError> {
    load_filtered_schema_options(schema, namespace, viewer, page, form_state, Some(true)).await
}

/// 携带初始表单状态并发加载 `schema` 中全部异步选项字段。
pub(crate) async fn load_schema_options_with_state(
    schema: &Schema,
    namespace: Option<&'static str>,
    viewer: &Viewer,
    page: &impl PageLanguage,
    form_state: &Value,
) -> Result<Map<String, Value>, ResourceError> {
    load_filtered_schema_options(schema, namespace, viewer, page, form_state, None).await
}

/// 仅并发加载未声明 `depends_on` 的 `Select::options_async_with` 字段（供弹窗 `.live()` 字段变更时补充刷新）。
pub(crate) async fn load_unscoped_stateful_schema_options(
    schema: &Schema,
    namespace: Option<&'static str>,
    viewer: &Viewer,
    page: &impl PageLanguage,
    form_state: &Value,
) -> Result<Map<String, Value>, ResourceError> {
    load_filtered_schema_options_inner(
        schema,
        namespace,
        viewer,
        page,
        form_state,
        Some(true),
        true,
    )
    .await
}

async fn load_filtered_schema_options(
    schema: &Schema,
    namespace: Option<&'static str>,
    viewer: &Viewer,
    page: &impl PageLanguage,
    form_state: &Value,
    only_stateful: Option<bool>,
) -> Result<Map<String, Value>, ResourceError> {
    load_filtered_schema_options_inner(
        schema,
        namespace,
        viewer,
        page,
        form_state,
        only_stateful,
        false,
    )
    .await
}

async fn load_filtered_schema_options_inner(
    schema: &Schema,
    namespace: Option<&'static str>,
    viewer: &Viewer,
    page: &impl PageLanguage,
    form_state: &Value,
    only_stateful: Option<bool>,
    skip_with_depends_on: bool,
) -> Result<Map<String, Value>, ResourceError> {
    let errors = BTreeMap::new();
    let ctx = ClosureCtx::for_render(&errors, form_state, viewer, RenderOperation::Direct, false)
        .with_language(page.locale(), page.catalog());
    let mut fields = FieldSet::default();
    fields.source(schema.clone().into_schema());
    fields.include_hidden_containers();
    if let Some(namespace) = namespace {
        fields.keep_namespace(namespace);
    }
    let loaders = collect_loaders(
        fields.entries(&ctx),
        &ctx,
        only_stateful,
        skip_with_depends_on,
    );
    if loaders.is_empty() {
        return Ok(Map::new());
    }
    let futures = loaders.into_iter().map(|(name, scope, loader)| {
        let input = AsyncOptionsInput {
            viewer: viewer.clone(),
            field: name.clone(),
            row_scope: (!scope.is_empty()).then_some(scope),
            form_state: form_state.clone(),
        };
        let future = loader(input);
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
    let Some(root) = ctx.peek("") else {
        return Vec::new();
    };
    let items = root
        .get(ASYNC_OPTIONS_KEY)
        .and_then(Value::as_object)
        .and_then(|cache| lookup_cached(cache, name))
        .or_else(|| {
            let scope = ctx.scope();
            if scope.is_empty() {
                return None;
            }
            let rel = name
                .strip_prefix(scope)
                .and_then(|rest| rest.strip_prefix('.'))?;
            root.get(scope)
                .and_then(|scoped| scoped.get(ASYNC_OPTIONS_KEY))
                .and_then(Value::as_object)
                .and_then(|cache| lookup_cached(cache, rel))
        });
    let Some(Value::Array(items)) = items else {
        return Vec::new();
    };
    items.iter().filter_map(deserialize_option).collect()
}

fn lookup_cached<'a>(cache: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    cache.get(name).or_else(|| {
        let template = normalize_repeater_key(name);
        (template != name)
            .then(|| cache.get(template.as_str()))
            .flatten()
    })
}

fn collect_loaders(
    initial: Vec<NestedField>,
    ctx: &ClosureCtx<'_>,
    only_stateful: Option<bool>,
    skip_with_depends_on: bool,
) -> Vec<(String, String, AsyncOptionsLoader)> {
    let mut queue: Vec<NestedField> = initial;
    let mut seen_templates = BTreeSet::new();
    let mut seen_loaders = BTreeSet::new();
    let mut loaders = Vec::new();
    let mut idx = 0;
    while idx < queue.len() {
        let name = queue[idx].name.clone();
        let scope = queue[idx].scope.clone();
        let async_loader = queue[idx].field.async_options.clone();
        let needs_state = queue[idx].field.async_options_needs_state;
        let has_depends_on = !queue[idx].field.reactivity.depends_on.is_empty();
        let template = queue[idx].field.template_nested.clone();
        idx += 1;
        if let Some(loader) = async_loader
            && only_stateful.is_none_or(|want| want == needs_state)
            && (!skip_with_depends_on || !has_depends_on)
            && seen_loaders.insert(name.clone())
        {
            loaders.push((name.clone(), scope.clone(), loader));
        }
        if let Some(template_render) = template
            && seen_templates.insert(name)
        {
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
    loaders
}

/// 把 `items.0.game_id` / `tags.2` 这类含数组下标的路径归一为 `items.*.game_id` / `tags.*`，匹配模板预加载缓存。
pub(crate) fn normalize_repeater_key(name: &str) -> String {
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
