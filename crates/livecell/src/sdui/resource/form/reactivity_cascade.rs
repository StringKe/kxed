//! `depends_on` 级联刷新：上游字段变化后重拉受影响下游选项，并按 `clear_when_not_in_options` 保留有效旧值、清理失效旧值。

use super::FormState;
use super::change::scoped_path;
use super::reactivity_options::{
    fetch_entry_remote_options, normalize_field_path, row_scope_of, store_remote_options,
};
#[cfg(feature = "fly")]
use crate::sdui::RenderOperation;
use crate::sdui::fields::remote_options::resolve_dep_path;
#[cfg(feature = "fly")]
use crate::sdui::schema::ClosureCtx;
use crate::sdui::schema::is_blank_value;
use crate::sdui::schema::nested::NestedField;
use crate::sdui::{EventCtx, LiveResult};
use crate::store::get_path;
use serde_json::Value;
#[cfg(feature = "fly")]
use std::collections::BTreeMap;
use std::collections::BTreeSet;

/// 刷新所有 `depends_on` 命中 `changed_paths` 的下游字段选项，返回因清理失效值而产生的新一轮变化路径。
pub(super) async fn refresh_dependents(
    form: &mut FormState,
    entries: &[NestedField],
    changed_paths: &BTreeSet<String>,
    ctx: &mut EventCtx<'_>,
) -> LiveResult<BTreeSet<String>> {
    let mut next_changed = BTreeSet::new();
    let targets = find_dependent_targets(entries, changed_paths);
    for (entry, concrete_name) in targets {
        let state = form.effective_state(ctx.fields());
        let Some(valid_values) =
            reload_dependent_options(form, entry, &concrete_name, &state, ctx).await
        else {
            continue;
        };
        if !entry.field.clear_when_not_in_options {
            continue;
        }
        let current = get_path(&state, &concrete_name);
        if is_blank_value(current) {
            continue;
        }
        if let Some(cleaned) = filter_stale_selection(current.unwrap(), &valid_values) {
            form.set_field(&concrete_name, cleaned, ctx);
            let _ = form.bump_field_seq(&concrete_name);
            next_changed.insert(concrete_name);
        }
    }
    Ok(next_changed)
}

fn find_dependent_targets<'a>(
    entries: &'a [NestedField],
    changed_paths: &BTreeSet<String>,
) -> Vec<(&'a NestedField, String)> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for entry in entries {
        if entry.field.reactivity.depends_on.is_empty() {
            continue;
        }
        if entry.name.contains(".*.") || entry.name.ends_with(".*") {
            for changed in changed_paths {
                let row = row_scope_of(changed);
                let Some(row_prefix) = row.as_deref() else {
                    continue;
                };
                let idx = row_prefix.rsplit('.').next().unwrap_or("0");
                let concrete = entry.name.replacen('*', idx, 1);
                if normalize_field_path(&concrete) != entry.name {
                    continue;
                }
                let hit =
                    entry.field.reactivity.depends_on.iter().any(|dep| {
                        changed_paths.contains(&resolve_dep_path(dep, Some(row_prefix)))
                    });
                if hit && seen.insert(concrete.clone()) {
                    out.push((entry, concrete));
                }
            }
        } else {
            let row = row_scope_of(&entry.name);
            let hit = entry
                .field
                .reactivity
                .depends_on
                .iter()
                .any(|dep| changed_paths.contains(&resolve_dep_path(dep, row.as_deref())));
            if hit && seen.insert(entry.name.clone()) {
                out.push((entry, entry.name.clone()));
            }
        }
    }
    out
}

async fn reload_dependent_options(
    form: &mut FormState,
    entry: &NestedField,
    concrete_name: &str,
    state: &Value,
    ctx: &mut EventCtx<'_>,
) -> Option<BTreeSet<String>> {
    #[cfg(feature = "fly")]
    if let Some(loader) = &entry.field.async_options {
        let seq = form.bump_seq();
        form.options_seq.insert(concrete_name.to_owned(), seq);
        let input = crate::sdui::fields::select::AsyncOptionsInput {
            viewer: ctx.viewer().clone(),
            field: concrete_name.to_owned(),
            row_scope: row_scope_of(concrete_name),
            form_state: state.clone(),
        };
        match loader(input).await {
            Ok(options) => {
                if form.options_seq.get(concrete_name).copied().unwrap_or(0) > seq {
                    return None;
                }
                let errors = BTreeMap::new();
                let closure_ctx = ClosureCtx::for_render(
                    &errors,
                    state,
                    ctx.viewer(),
                    RenderOperation::Event,
                    false,
                )
                .with_language(ctx.locale(), ctx.catalog());
                let valid = options
                    .iter()
                    .map(|opt| opt.value.get(&closure_ctx))
                    .collect();
                let serialized = crate::sdui::fields::select::async_options::serialize_options(
                    &options,
                    &closure_ctx,
                );
                form.async_options
                    .insert(concrete_name.to_owned(), serialized);
                return Some(valid);
            }
            Err(err) => {
                let msg = err.localized_message(&*ctx);
                ctx.add_error(scoped_path(form.scope.as_deref(), concrete_name), msg);
                return None;
            }
        }
    }
    if entry.field.remote_options_loader.is_some() || entry.field.options_procedure.is_some() {
        let seq = form.bump_seq();
        form.options_seq.insert(concrete_name.to_owned(), seq);
        match fetch_entry_remote_options(entry, concrete_name, "", 1, state, ctx).await {
            Ok((mut options, more)) => {
                if form.options_seq.get(concrete_name).copied().unwrap_or(0) > seq {
                    return None;
                }
                let valid: BTreeSet<String> = options
                    .iter()
                    .filter_map(|item| item.get("value").and_then(Value::as_str).map(str::to_owned))
                    .collect();
                store_remote_options(form, concrete_name, 1, &mut options, more, ctx);
                return Some(valid);
            }
            Err(msg) => {
                ctx.add_error(scoped_path(form.scope.as_deref(), concrete_name), msg);
                return None;
            }
        }
    }
    None
}

/// 若旧值仍全部有效返回 `None`（保留原值）；若存在失效项则返回清理后的新值。
fn filter_stale_selection(current: &Value, valid: &BTreeSet<String>) -> Option<Value> {
    match current {
        Value::String(text) => {
            (!text.is_empty() && !valid.contains(text)).then(|| Value::String(String::new()))
        }
        Value::Number(num) => {
            let text = num.to_string();
            (!valid.contains(&text)).then(|| Value::String(String::new()))
        }
        Value::Array(items) => {
            let kept: Vec<Value> = items
                .iter()
                .filter(|item| match item {
                    Value::String(s) => valid.contains(s),
                    Value::Number(n) => valid.contains(&n.to_string()),
                    _ => false,
                })
                .cloned()
                .collect();
            (kept.len() != items.len()).then_some(Value::Array(kept))
        }
        _ => None,
    }
}
