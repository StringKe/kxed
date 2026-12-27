//! 导入模板、上传页说明、列名映射与行写入共用的 `FormScope::Import` 可写字段清单与点分路径写入。

use super::TransferRequest;
use crate::fly::resource::{FormScope, ResourceContract};
use crate::sdui::schema::derived::FieldSet;
use crate::sdui::schema::field::humanize;
use crate::sdui::schema::nested::NestedField;
use crate::sdui::{ClosureCtx, IntoSchema, RenderOperation, Schema};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// 导入模板、说明文案、列名映射与错误提示共用的单个可写字段定义。
pub(super) struct ImportField {
    pub name: String,
    pub label: String,
    pub required: bool,
}

pub(super) fn fields<R: ResourceContract>(
    resource: &R,
    request: &TransferRequest,
) -> Vec<ImportField> {
    let form = resource.form_for(FormScope::Import);
    fields_from_schema(resource, &form, request)
}

pub(super) fn fields_from_schema<R: ResourceContract>(
    resource: &R,
    form: &Schema,
    request: &TransferRequest,
) -> Vec<ImportField> {
    let errors = BTreeMap::new();
    let record = resource.blank_form_for(&request.viewer);
    let ctx = ClosureCtx::for_render(
        &errors,
        &record,
        &request.viewer,
        RenderOperation::Direct,
        false,
    )
    .with_language(request.language.locale(), request.language.catalog());
    let mut field_set = FieldSet::default();
    field_set.source(form.clone().into_schema());
    field_set
        .entries(&ctx)
        .into_iter()
        .filter(|entry| is_importable_entry(entry, &ctx))
        .map(|entry| {
            let prepared = entry.field.prepare(&ctx);
            let field_ctx = prepared.ctx();
            let declared = entry
                .field
                .label
                .as_ref()
                .map(|label| label.get(&field_ctx))
                .filter(|label| !label.is_empty());
            let label = declared.unwrap_or_else(|| humanize(&entry.name));
            let required = entry.field.is_required(&field_ctx);
            ImportField {
                name: entry.name,
                label,
                required,
            }
        })
        .collect()
}

fn is_importable_entry(entry: &NestedField, ctx: &ClosureCtx<'_>) -> bool {
    if !entry.scope.is_empty() || entry.field.sensitive || entry.field.nested.is_some() {
        return false;
    }
    if !is_importable_path(&entry.name) {
        return false;
    }
    let prepared = entry.field.prepare(ctx);
    let field_ctx = prepared.ctx();
    if !entry.field.visible.get(&field_ctx) || !entry.field.is_interactive(&field_ctx) {
        return false;
    }
    entry
        .field
        .dehydrate
        .saved
        .as_ref()
        .is_none_or(|saved| saved.get(&field_ctx))
}

fn is_importable_path(path: &str) -> bool {
    !path.is_empty()
        && path
            .split('.')
            .all(|segment| !segment.is_empty() && segment.parse::<usize>().is_err())
}

pub(super) fn set_import_path(store: &mut Value, path: &str, value: Value) -> Result<(), String> {
    if !is_importable_path(path) {
        return Err(format!("column `{path}` cannot be represented"));
    }
    let mut segments = path.split('.');
    let mut current = store;
    while let Some(segment) = segments.next() {
        let is_leaf = segments.clone().next().is_none();
        let entries = current
            .as_object_mut()
            .ok_or_else(|| format!("column `{path}` conflicts with a non-object value"))?;
        if is_leaf {
            if matches!(
                entries.get(segment),
                Some(Value::Object(_) | Value::Array(_))
            ) {
                return Err(format!("column `{path}` conflicts with a nested value"));
            }
            entries.insert(segment.to_owned(), value);
            return Ok(());
        }
        let next = entries
            .entry(segment.to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        if next.is_null() {
            *next = Value::Object(Map::new());
        }
        if !next.is_object() {
            return Err(format!("column `{path}` conflicts with a non-object value"));
        }
        current = next;
    }
    Err(format!("column `{path}` cannot be represented"))
}
