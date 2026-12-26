//! 表单远程选项事件认领与模板字段收集辅助。

use super::FormState;
use super::change::scoped_path;
use crate::sdui::fields::remote_options::{self, RemoteOptionsQuery};
use crate::sdui::schema::derived::FieldSet;
use crate::sdui::schema::nested::{Collector, NestedField};
use crate::sdui::schema::{ClosureCtx, IntoSchema, OptionsTrigger, Schema, resolve_sibling};
use crate::sdui::{ComponentEvent, ComponentOperation, EventCtx, LiveResult, RenderOperation};
use crate::store::get_path;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::PoisonError;

/// 将 `skus.0.code` 归一为 `skus.*.code`，匹配 Repeater 模板字段定义。
pub(super) fn normalize_field_path(path: &str) -> String {
    path.split('.')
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

pub(super) fn row_scope_of(path: &str) -> Option<String> {
    path.rsplit_once('.').map(|(parent, _)| parent.to_owned())
}

/// 收集 schema 全部字段（穿透隐藏容器并展开 Repeater 模板行）。
pub(super) fn collect_schema_fields(
    schema: &Schema,
    state: &Value,
    ctx: &EventCtx<'_>,
) -> Vec<NestedField> {
    let errors = BTreeMap::new();
    let closure_ctx =
        ClosureCtx::for_render(&errors, state, ctx.viewer(), RenderOperation::Event, false)
            .with_language(ctx.locale(), ctx.catalog());
    let mut fields = FieldSet::default();
    fields.source(schema.clone().into_schema());
    #[cfg(feature = "fly")]
    fields.include_hidden_containers();
    let mut queue = fields.entries(&closure_ctx);
    let mut seen_templates = BTreeSet::new();
    let mut idx = 0;
    while idx < queue.len() {
        let name = queue[idx].name.clone();
        let scope = queue[idx].scope.clone();
        let template = queue[idx].field.template_nested.clone();
        idx += 1;
        if let Some(template_render) = template
            && seen_templates.insert(name)
        {
            let collector = Collector::default();
            let scoped = if scope.is_empty() {
                closure_ctx
            } else {
                closure_ctx.for_scope(&scope)
            };
            #[cfg(feature = "fly")]
            let scope_ctx = scoped.collecting_all_into(&collector);
            #[cfg(not(feature = "fly"))]
            let scope_ctx = scoped.collecting_into(&collector);
            template_render(&scope_ctx);
            let nested = collector
                .into_inner()
                .unwrap_or_else(PoisonError::into_inner);
            queue.extend(nested);
        }
    }
    queue
}

pub(super) fn match_field_entry<'a>(
    entries: &'a [NestedField],
    path: &str,
) -> Option<&'a NestedField> {
    if let Some(exact) = entries.iter().find(|entry| entry.name == path) {
        return Some(exact);
    }
    let normalized = normalize_field_path(path);
    (normalized != path)
        .then(|| entries.iter().find(|entry| entry.name == normalized))
        .flatten()
}

/// 认领 `Select::remote` / `Select::remote_options` 的搜索与翻页事件（支持 Repeater 行内与序号乱序保护）。
pub(super) async fn handle_remote_options_event(
    form: &mut FormState,
    schema: &Schema,
    event: &ComponentEvent,
    ctx: &mut EventCtx<'_>,
) -> LiveResult<bool> {
    let ComponentOperation::Update { value } = &event.operation else {
        return Ok(false);
    };
    let Some(raw_path) = event.target.strip_prefix("field:") else {
        return Ok(false);
    };
    let path = match form.scope.as_deref() {
        Some(scope) => match raw_path.strip_prefix(scope) {
            Some(rest) if rest.starts_with('.') => &rest[1..],
            _ => return Ok(false),
        },
        None => raw_path,
    };
    let (name, control) = path.rsplit_once(':').unwrap_or((path, ""));
    let (name, control) = match control {
        "search" | "page" | "mention" => (name, control),
        _ => (path, ""),
    };
    let state = form.current(ctx.fields());
    let entries = collect_schema_fields(schema, &state, ctx);
    let Some(entry) = match_field_entry(&entries, name) else {
        return Ok(false);
    };
    let has_remote =
        entry.field.options_procedure.is_some() || entry.field.remote_options_loader.is_some();
    if !has_remote {
        return Ok(false);
    }
    let text = value.as_str().unwrap_or_default();
    let (search, page) = match (entry.field.options_trigger, control) {
        (OptionsTrigger::Search, "search") => (text.to_owned(), 1),
        (OptionsTrigger::Search, "page") => {
            let prev_search = get_path(&state, &format!("{name}:search"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            (prev_search, value.as_u64().unwrap_or(0).saturating_add(1))
        }
        (OptionsTrigger::Text, "") => (text.to_owned(), 1),
        (OptionsTrigger::Mention, "mention") => (text.chars().skip(1).collect::<String>(), 1),
        _ => return Ok(false),
    };
    let seq = form.bump_seq();
    form.options_seq.insert(name.to_owned(), seq);
    let result = fetch_entry_remote_options(entry, name, &search, page, &state, ctx).await;
    // 过期响应直接丢弃，避免慢搜索覆盖更新的查询结果。
    if form.options_seq.get(name).copied().unwrap_or(0) > seq {
        return Ok(true);
    }
    match result {
        Ok((mut options, more)) => {
            store_remote_options(form, name, page, &mut options, more, ctx);
        }
        Err(message) => {
            ctx.add_error(scoped_path(form.scope.as_deref(), name), message);
        }
    }
    Ok(true)
}

pub(super) async fn fetch_entry_remote_options(
    entry: &NestedField,
    name: &str,
    search: &str,
    page: u64,
    state: &Value,
    ctx: &EventCtx<'_>,
) -> Result<(Vec<Value>, bool), String> {
    let current_val = get_path(state, name).cloned().unwrap_or(Value::Null);
    let row_scope = row_scope_of(name);
    if let Some(loader) = &entry.field.remote_options_loader {
        let query = RemoteOptionsQuery {
            viewer: ctx.viewer().clone(),
            search: search.to_owned(),
            page,
            selected: remote_options::selected_values(&current_val),
            field: name.to_owned(),
            row_scope,
            form_state: state.clone(),
        };
        let loaded = loader(query)
            .await
            .map_err(|err| err.localized_message(ctx))?;
        let errors = BTreeMap::new();
        let closure_ctx =
            ClosureCtx::for_render(&errors, state, ctx.viewer(), RenderOperation::Event, false)
                .with_language(ctx.locale(), ctx.catalog());
        let options = remote_options::serialize_remote_options(&loaded.options, &closure_ctx);
        return Ok((options, loaded.has_more));
    }
    let Some(procedure) = entry.field.options_procedure else {
        return Ok((Vec::new(), false));
    };
    let context = build_dependency_context(
        &entry.field.reactivity.depends_on,
        row_scope.as_deref(),
        state,
    );
    let procedures = ctx.procedures().map_err(|err| err.to_string())?;
    remote_options::fetch(procedures, procedure, search, page, current_val, context)
        .await
        .map_err(|err| err.to_string())
}

pub(super) fn build_dependency_context(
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

pub(super) fn resolve_dep_path(dep: &str, row_scope: Option<&str>) -> String {
    if let Some(abs) = dep.strip_prefix('/') {
        abs.to_owned()
    } else {
        resolve_sibling(row_scope, dep)
    }
}

pub(super) fn store_remote_options(
    form: &mut FormState,
    name: &str,
    page: u64,
    options: &mut Vec<Value>,
    more: bool,
    ctx: &mut EventCtx<'_>,
) {
    let opt_key = remote_options::options_key(name);
    let more_key = remote_options::more_key(name);
    if page > 1
        && let Some(Value::Array(loaded)) = get_path(&form.initial, &opt_key).cloned()
    {
        options.splice(0..0, loaded);
    }
    let options_val = Value::Array(std::mem::take(options));
    let more_val = Value::Bool(more);
    overlay_path(&mut form.initial, &opt_key, options_val.clone());
    overlay_path(&mut form.initial, &more_key, more_val.clone());
    ctx.write_field(scoped_path(form.scope.as_deref(), &opt_key), options_val);
    ctx.write_field(scoped_path(form.scope.as_deref(), &more_key), more_val);
}

pub(super) fn overlay_path(root: &mut Value, path: &str, value: Value) {
    let segments: Vec<&str> = path.split('.').collect();
    let mut cursor = root;
    for (idx, segment) in segments.iter().enumerate() {
        let is_last = idx + 1 == segments.len();
        if let Ok(offset) = segment.parse::<usize>() {
            if !cursor.is_array() {
                *cursor = Value::Array(Vec::new());
            }
            let items = cursor.as_array_mut().expect("array initialized");
            if offset >= items.len() {
                return;
            }
            if is_last {
                items[offset] = value;
                return;
            }
            cursor = &mut items[offset];
            continue;
        }
        if !cursor.is_object() {
            *cursor = Value::Object(Map::new());
        }
        let map = cursor.as_object_mut().expect("object initialized");
        if is_last {
            map.insert((*segment).to_owned(), value);
            return;
        }
        let next_is_index = segments[idx + 1].parse::<usize>().is_ok();
        cursor = map.entry((*segment).to_owned()).or_insert_with(|| {
            if next_is_index {
                Value::Array(Vec::new())
            } else {
                Value::Object(Map::new())
            }
        });
    }
}
