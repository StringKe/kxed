//! 导入模板、上传页说明、列名映射与行写入共用的 `FormScope::Import` 字段清单、表头消歧与按行可写判定。

use super::TransferRequest;
use crate::fly::resource::{FormScope, ResourceContract};
use crate::sdui::schema::derived::FieldSet;
use crate::sdui::schema::field::humanize;
use crate::sdui::schema::nested::NestedField;
use crate::sdui::{ClosureCtx, IntoSchema, RenderOperation, Schema};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// 表单字段在导入管线中的静态分类。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FieldStatus {
    Importable,
    Restricted,
    UnsupportedPath,
}

/// 导入模板、说明文案、列名映射与错误提示共用的单个字段定义。
pub(super) struct ImportField {
    pub name: String,
    pub label: String,
    pub required: bool,
    pub status: FieldStatus,
}

/// 单个上传表头的映射归类。
pub(super) enum ColumnTarget {
    Importable(String),
    Restricted,
    UnsupportedPath,
    Unknown,
}

pub(super) fn fields<R: ResourceContract>(
    resource: &R,
    request: &TransferRequest,
) -> Vec<ImportField> {
    let form = resource.form_for(FormScope::Import);
    all_fields_from_schema(resource, &form, request)
        .into_iter()
        .filter(|field| field.status == FieldStatus::Importable)
        .collect()
}

pub(super) fn all_fields_from_schema<R: ResourceContract>(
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
    field_set.include_hidden_containers();
    field_set.source(form.clone().into_schema());
    field_set
        .entries(&ctx)
        .into_iter()
        .map(|entry| {
            let status = classify_entry(&entry, &ctx);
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
                status,
            }
        })
        .collect()
}

fn classify_entry(entry: &NestedField, ctx: &ClosureCtx<'_>) -> FieldStatus {
    if !entry.scope.is_empty() || entry.field.sensitive || entry.field.nested.is_some() {
        return FieldStatus::Restricted;
    }
    if !is_importable_path(&entry.name) {
        return FieldStatus::UnsupportedPath;
    }
    let prepared = entry.field.prepare(ctx);
    let field_ctx = prepared.ctx();
    let statically_hidden =
        entry.field.visible.is_constant() && !entry.field.visible.get(&field_ctx);
    let statically_disabled =
        entry.field.disabled.is_constant() && entry.field.disabled.get(&field_ctx);
    let statically_readonly =
        entry.field.readonly.is_constant() && entry.field.readonly.get(&field_ctx);
    let statically_unsaved = entry
        .field
        .dehydrate
        .saved
        .as_ref()
        .is_some_and(|saved| saved.is_constant() && !saved.get(&field_ctx));
    if statically_hidden || statically_disabled || statically_readonly || statically_unsaved {
        FieldStatus::Restricted
    } else {
        FieldStatus::Importable
    }
}

pub(super) fn map_headers(
    headers: &[String],
    declared: &[ImportField],
) -> Result<Vec<ColumnTarget>, String> {
    let mut mapped = Vec::with_capacity(headers.len());
    for header in headers {
        mapped.push(match_header(header, declared)?);
    }
    Ok(mapped)
}

fn match_header(header: &str, declared: &[ImportField]) -> Result<ColumnTarget, String> {
    let exact = exact_col(header);
    let cleaned = normalize_col(header);
    let exact_matches: Vec<&ImportField> = declared
        .iter()
        .filter(|field| field.name == exact)
        .collect();
    let norm_name_matches: Vec<&ImportField> = declared
        .iter()
        .filter(|field| normalize_col(&field.name) == cleaned)
        .collect();
    let label_matches: Vec<&ImportField> = declared
        .iter()
        .filter(|field| normalize_col(&field.label) == cleaned)
        .collect();

    if !exact_matches.is_empty() {
        return resolve_tier(
            header,
            &exact_matches,
            has_importable(&norm_name_matches) || has_importable(&label_matches),
        );
    }
    if !norm_name_matches.is_empty() {
        return resolve_tier(header, &norm_name_matches, has_importable(&label_matches));
    }
    if !label_matches.is_empty() {
        return resolve_tier(header, &label_matches, false);
    }
    Ok(ColumnTarget::Unknown)
}

fn resolve_tier(
    header: &str,
    matches: &[&ImportField],
    collides_with_importable: bool,
) -> Result<ColumnTarget, String> {
    if matches.len() > 1 {
        return Err(ambiguous_header(header));
    }
    match matches[0].status {
        FieldStatus::Importable => Ok(ColumnTarget::Importable(matches[0].name.clone())),
        FieldStatus::Restricted => {
            if collides_with_importable {
                Err(ambiguous_header(header))
            } else {
                Ok(ColumnTarget::Restricted)
            }
        }
        FieldStatus::UnsupportedPath => {
            if collides_with_importable {
                Err(ambiguous_header(header))
            } else {
                Ok(ColumnTarget::UnsupportedPath)
            }
        }
    }
}

fn has_importable(matches: &[&ImportField]) -> bool {
    matches
        .iter()
        .any(|field| field.status == FieldStatus::Importable)
}

fn ambiguous_header(header: &str) -> String {
    format!("column `{header}` is ambiguous; use the exact field name")
}

fn exact_col(raw: &str) -> &str {
    raw.trim().trim_end_matches('*').trim()
}

fn normalize_col(raw: &str) -> String {
    exact_col(raw).to_ascii_lowercase()
}

/// 按当前实际行求值每个可导入列的可见性、可编辑性与保存开关；本行不采用的列等同于文件里没有这一列，不参与其他字段的取值、条件和校验，只在回执里写明。
pub(super) fn prepare_row_data(
    form: &Schema,
    request: &TransferRequest,
    base: &Value,
    headers: &[String],
    mapped: &[ColumnTarget],
    cells: &[String],
) -> Result<(Value, Vec<String>), String> {
    let mut blocked = vec![false; mapped.len()];
    let mut active: Vec<bool> = mapped
        .iter()
        .map(|t| matches!(t, ColumnTarget::Importable(_)))
        .collect();
    let mut seen: Vec<Vec<bool>> = Vec::new();
    let errors = BTreeMap::new();
    let mut field_set = FieldSet::default();
    field_set.source(form.clone().into_schema());
    let restricted = |adopted: &[bool]| -> Vec<String> {
        mapped
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                (matches!(t, ColumnTarget::Importable(_)) && !adopted[i] && !cells[i].is_empty())
                    .then(|| headers[i].clone())
            })
            .collect()
    };

    for _ in 0..(mapped.len() + 1).saturating_mul(mapped.len() + 2) {
        let mut data = base.clone();
        for (idx, (target, cell)) in mapped.iter().zip(cells).enumerate() {
            if active[idx]
                && let ColumnTarget::Importable(field) = target
            {
                set_import_path(&mut data, field, Value::String(cell.clone()))?;
            }
        }
        let ctx = ClosureCtx::for_render(
            &errors,
            &data,
            &request.viewer,
            RenderOperation::Event,
            false,
        )
        .with_language(request.language.locale(), request.language.catalog());
        let entries = field_set.entries(&ctx);
        let next_active: Vec<bool> = mapped
            .iter()
            .enumerate()
            .map(|(i, t)| {
                !blocked[i]
                    && matches!(t, ColumnTarget::Importable(f) if is_writable_on_row(&entries, f, &ctx))
            })
            .collect();
        if next_active == active {
            return Ok((data, restricted(&active)));
        }
        seen.push(active);
        if let Some(cycle_start) = seen.iter().position(|state| state == &next_active) {
            for (idx, flag) in blocked.iter_mut().enumerate() {
                if !seen[cycle_start..].iter().all(|state| state[idx]) {
                    *flag = true;
                }
            }
            active = (0..mapped.len())
                .map(|i| !blocked[i] && matches!(mapped[i], ColumnTarget::Importable(_)))
                .collect();
            seen.clear();
        } else {
            active = next_active;
        }
    }
    Ok((base.clone(), restricted(&vec![false; mapped.len()])))
}

fn is_writable_on_row(entries: &[NestedField], field_name: &str, ctx: &ClosureCtx<'_>) -> bool {
    let Some(entry) = entries
        .iter()
        .find(|entry| entry.scope.is_empty() && entry.name == field_name)
    else {
        return false;
    };
    if entry.field.sensitive || entry.field.nested.is_some() {
        return false;
    }
    let prepared = entry.field.prepare(ctx);
    let field_ctx = prepared.ctx();
    if !entry.field.is_visible(&field_ctx) || !entry.field.is_interactive(&field_ctx) {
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
