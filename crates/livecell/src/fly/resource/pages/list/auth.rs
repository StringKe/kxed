use super::ListPage;
use crate::fly::resource::access::{
    authorize, authorize_batch_checked, authorize_bounded, settle_row,
};
use crate::fly::resource::procedures as slots;
use crate::fly::resource::{
    ActionKind, ResourceAccess, ResourceContract, ResourceError, ResourceOperation,
};
use crate::sdui::table::MemoryRecords;
use crate::sdui::{ProcedureRunner, Table, Viewer, cell_text};
use futures_util::FutureExt;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

#[derive(Clone, Default)]
pub(super) struct InlineGrants {
    procedures: BTreeMap<(&'static str, String), bool>,
    actions: BTreeMap<(String, String), bool>,
    patch: BTreeMap<String, bool>,
}

impl InlineGrants {
    pub(super) fn clear(&mut self) {
        self.procedures.clear();
        self.actions.clear();
        self.patch.clear();
    }

    pub(super) fn procedure_allowed(&self, procedure: &'static str, key: &str) -> bool {
        self.procedures
            .get(&(procedure, key.to_owned()))
            .copied()
            .unwrap_or(false)
    }

    pub(super) fn action_allowed(&self, action: &str, key: &str) -> bool {
        self.actions
            .get(&(action.to_owned(), key.to_owned()))
            .copied()
            .unwrap_or(false)
    }

    pub(super) fn patch_allowed(&self, key: &str) -> bool {
        self.patch.get(key).copied().unwrap_or(false)
    }
}

impl<R: ResourceContract> ListPage<R> {
    pub(super) fn reject(&mut self, error: ResourceError) {
        self.access = ResourceAccess::none();
        self.row_access.clear();
        self.inline_grants.clear();
        self.actions.clear();
        self.table.set_source(Arc::new(MemoryRecords::new([])));
        self.header_widgets.clear();
        self.filter_options.clear();
        self.revealed_secret = None;
        self.feedback.clear();
        self.error = Some(error);
    }

    /// 可重试失败原样交回调用方，不固定拒绝态；终局失败才清空页面。
    pub(super) async fn authorize_list(&mut self, viewer: &Viewer) -> Result<bool, ResourceError> {
        if self.error.is_some() {
            return Ok(false);
        }
        match authorize(
            self.resource.as_ref(),
            viewer,
            None,
            ResourceOperation::List,
        )
        .await
        .and_then(|access| match self.trash {
            true => access.require(ResourceOperation::Restore),
            false => Ok(access),
        }) {
            Ok(access) => {
                self.access = access;
                Ok(true)
            }
            Err(error) if error.is_retryable() => Err(error),
            Err(error) => {
                self.reject(error);
                Ok(false)
            }
        }
    }

    pub(super) async fn authorize_rows(
        &mut self,
        viewer: &Viewer,
        runner: Option<&dyn ProcedureRunner>,
    ) -> Result<(), ResourceError> {
        authorize_loaded_rows(
            self.resource.as_ref(),
            &self.table,
            &mut self.actions,
            &mut self.row_access,
            &mut self.inline_grants,
            &self.access,
            self.trash,
            viewer,
            runner,
        )
        .await
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn authorize_loaded_rows<R: ResourceContract>(
    resource: &R,
    table: &crate::sdui::table::TableState,
    actions: &mut crate::fly::resource::actions::ActionState,
    row_access_out: &mut BTreeMap<String, ResourceAccess>,
    inline_grants_out: &mut InlineGrants,
    access: &ResourceAccess,
    trash: bool,
    viewer: &Viewer,
    runner: Option<&dyn ProcedureRunner>,
) -> Result<(), ResourceError> {
    // 取数失败由表格自己呈现：永久失败（如无效游标）已清空快照，页面保持可操作以便改查询；
    // 拒权只由 authorize_list 判定。主键解析不了的行是数据缺陷，重试不会变好：只收回该行的权限与动作。
    let loaded = table.loaded_records();
    let mut missing_key_sample: Option<Vec<String>> = None;
    let mut row_values = Vec::with_capacity(loaded.len());
    let rows: Vec<(String, R::Id)> = loaded
        .into_iter()
        .filter_map(|row| {
            let value = row.value();
            let key = cell_text(value.get(R::key_field()));
            if key.is_empty() {
                if missing_key_sample.is_none() {
                    missing_key_sample = Some(
                        value
                            .as_object()
                            .map(|map| map.keys().cloned().collect())
                            .unwrap_or_default(),
                    );
                }
                return None;
            }
            key.parse::<R::Id>().ok().map(|id| {
                row_values.push((key.clone(), value.clone()));
                (key, id)
            })
        })
        .collect();
    if let Some(available_fields) = missing_key_sample {
        tracing::warn!(
            target: "kxed::livecell",
            resource = %R::label(),
            key_field = R::key_field(),
            ?available_fields,
            "Fly list record is missing key_field; row links and row actions will be hidden for affected rows"
        );
    }
    let page = slots::prefetch::<R>(rows.iter().map(|(key, _)| key.clone()).collect()).await?;
    let row_ids: Vec<R::Id> = rows.iter().map(|(_, id)| id.clone()).collect();
    let grants = slots::with_prefetch(page, async {
        authorize_batch_checked(resource, viewer, &row_ids).await
    })
    .await?;
    let row_access: BTreeMap<String, ResourceAccess> = rows
        .iter()
        .map(|(key, _)| key.clone())
        .zip(grants)
        .collect();
    if trash {
        actions.clear();
        inline_grants_out.clear();
    } else {
        actions
            .refresh_rows(resource, viewer, runner, row_access.keys().cloned())
            .await?;
        actions.set_record_values(row_values);
        if !resource.supports_create() || !access.allows(ResourceOperation::Create) {
            actions.withhold(ActionKind::Import);
        }
        let table_def = resource.table_for(table);
        refresh_inline_grants(
            resource,
            &table_def,
            &rows,
            viewer,
            runner,
            inline_grants_out,
        )
        .await?;
    }
    *row_access_out = row_access;
    Ok(())
}

async fn refresh_inline_grants<R: ResourceContract>(
    resource: &R,
    table_def: &Table,
    rows: &[(String, R::Id)],
    viewer: &Viewer,
    runner: Option<&dyn ProcedureRunner>,
    out: &mut InlineGrants,
) -> Result<(), ResourceError> {
    out.clear();
    if rows.is_empty() {
        return Ok(());
    }
    let slots = R::procedures();
    let inline_cols = table_def.inline_columns();
    let mut procedures = BTreeSet::new();
    for &(_, _, proc_name) in &inline_cols {
        if let Some(proc_name) = proc_name {
            procedures.insert(proc_name);
        }
    }
    if let Some(slots) = &slots {
        for &(_, proc_name) in slots.inline_actions() {
            procedures.insert(proc_name);
        }
        if let Some(patch) = slots.patch_procedure() {
            procedures.insert(patch);
        }
    }
    let declared_actions = resource.actions();
    let mut manual_actions = Vec::new();
    for &(col, action_name, col_proc) in &inline_cols {
        let has_proc = col_proc.is_some()
            || slots
                .as_ref()
                .and_then(|s| s.inline_action_procedure(col))
                .is_some();
        if has_proc {
            continue;
        }
        let Some(action_name) = action_name else {
            continue;
        };
        if let Some(bound) = declared_actions
            .iter()
            .find(|a| a.name() == action_name)
            .and_then(|a| a.bound_procedure())
        {
            procedures.insert(bound);
            manual_actions.push((action_name.to_owned(), Some(bound)));
        } else {
            manual_actions.push((action_name.to_owned(), None));
        }
    }
    let keys: Vec<String> = rows.iter().map(|(k, _)| k.clone()).collect();
    for proc_name in procedures {
        let grants = admit_procedure_rows(proc_name, &keys, viewer, runner).await?;
        for (key, allowed) in keys.iter().zip(grants) {
            out.procedures.insert((proc_name, key.clone()), allowed);
        }
    }
    if let Some(patch) = slots.as_ref().and_then(|s| s.patch_procedure()) {
        for key in &keys {
            let allowed = out.procedure_allowed(patch, key);
            out.patch.insert(key.clone(), allowed);
        }
    }
    for (action_name, bound) in manual_actions {
        if let Some(proc_name) = bound {
            for key in &keys {
                let allowed = out.procedure_allowed(proc_name, key);
                out.actions
                    .insert((action_name.clone(), key.clone()), allowed);
            }
        } else {
            let decisions = authorize_bounded(rows.iter().map(|(_, id)| {
                FutureExt::map(
                    resource.authorize_action(viewer, &action_name, Some(id)),
                    |res| settle_row(res, false),
                )
            }))
            .await?;
            for ((key, _), allowed) in rows.iter().zip(decisions) {
                out.actions
                    .insert((action_name.clone(), key.clone()), allowed);
            }
        }
    }
    Ok(())
}

async fn admit_procedure_rows(
    procedure: &'static str,
    keys: &[String],
    viewer: &Viewer,
    runner: Option<&dyn ProcedureRunner>,
) -> Result<Vec<bool>, ResourceError> {
    let Some(runner) = runner else {
        return Ok(vec![false; keys.len()]);
    };
    let bound = runner.describe(procedure).is_some_and(|info| info.bound);
    if bound {
        let values = keys.iter().cloned().map(Value::String).collect();
        Ok(runner.admit_many(viewer, procedure, values).await?)
    } else {
        let decided = runner.admit_many(viewer, procedure, Vec::new()).await?;
        let allowed = decided.first().copied().unwrap_or(false);
        Ok(vec![allowed; keys.len()])
    }
}

pub(super) async fn call_slot_with_id<I: std::fmt::Display>(
    ctx: &crate::sdui::EventCtx<'_>,
    procedure: &'static str,
    patch: &Value,
    id: &I,
) -> Result<(), ResourceError> {
    let input = crate::fly::resource::procedures::with_id(patch, id);
    ctx.procedures()?.call(procedure, input).await?;
    Ok(())
}

pub(super) fn scalar_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}
