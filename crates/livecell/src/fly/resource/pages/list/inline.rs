use super::ListPage;
use crate::fly::i18n;
use crate::fly::resource::access::authorize;
use crate::fly::resource::feedback::notify_error;
use crate::fly::resource::procedures as slots;
use crate::fly::resource::{audit, denied};
use crate::fly::resource::{
    ActionTarget, ResourceAccess, ResourceContract, ResourceError, ResourceErrorKind,
    ResourceOperation,
};
use crate::sdui::table::TableEdit;
use crate::sdui::{cell_text, ClosureCtx, ComponentEvent, EventCtx, RenderOperation, Table};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub(super) async fn admit_live_procedure(
    ctx: &EventCtx<'_>,
    procedure: &'static str,
    keys: &[String],
) -> Result<(), ResourceError> {
    let procedures = ctx.procedures()?;
    let bound = procedures
        .describe(procedure)
        .is_some_and(|info| info.bound);
    let allowed = if bound {
        let values = keys.iter().cloned().map(Value::String).collect();
        let decided = procedures.admit_many(procedure, values).await?;
        decided.len() == keys.len() && decided.into_iter().all(|v| v)
    } else {
        procedures.admit(procedure).await?
    };
    if allowed {
        Ok(())
    } else {
        Err(ResourceError::operation(ResourceErrorKind::Denied))
    }
}

impl<R: ResourceContract> ListPage<R> {
    /// 按当前页已授权更新集合与列级绑定自动禁用无权行内编辑的单元格。
    pub(super) fn apply_inline_editability(&self, table: Table) -> Table {
        let slots = R::procedures();
        let mut proc_columns: BTreeMap<String, &'static str> = BTreeMap::new();
        let mut action_columns: BTreeMap<String, String> = BTreeMap::new();
        for (col, action_name, col_proc) in table.inline_columns() {
            let bound =
                col_proc.or_else(|| slots.as_ref().and_then(|s| s.inline_action_procedure(col)));
            if let Some(proc_name) = bound {
                proc_columns.insert(col.to_owned(), proc_name);
            } else if let Some(action_name) = action_name {
                action_columns.insert(col.to_owned(), action_name.to_owned());
            }
        }
        if let Some(slots) = &slots {
            for &(col, proc_name) in slots.inline_actions() {
                proc_columns.entry(col.to_owned()).or_insert(proc_name);
            }
        }
        let key_field = R::key_field();
        let row_access = self.row_access.clone();
        let inline_grants = self.inline_grants.clone();
        let require_update = slots
            .as_ref()
            .is_none_or(|s| s.access.is_some() || s.update.is_some());
        let has_patch = slots
            .as_ref()
            .is_some_and(|s| s.patch_procedure().is_some());
        table.column_editable_if(move |column, row_ctx| {
            let key = cell_text(row_ctx.get(key_field));
            if key.is_empty() {
                return false;
            }
            if let Some(&proc_name) = proc_columns.get(column) {
                let proc_ok = inline_grants.procedure_allowed(proc_name, &key);
                let update_ok = !require_update || allows_update(&row_access, &key);
                return proc_ok && update_ok;
            }
            if let Some(action_name) = action_columns.get(column) {
                return inline_grants.action_allowed(action_name, &key);
            }
            if has_patch {
                let patch_ok = inline_grants.patch_allowed(&key);
                let update_ok = !require_update || allows_update(&row_access, &key);
                return patch_ok && update_ok;
            }
            allows_update(&row_access, &key)
        })
    }

    pub(super) async fn inline_edit(&mut self, event: &ComponentEvent, ctx: &mut EventCtx<'_>) {
        let schema_ctx = event_schema_ctx(ctx);
        let table_def = self.resource.table_for(&self.table);
        let Some(edit) = table_def.edit(&schema_ctx, event) else {
            self.reload(ctx).await;
            notify_error(ctx, &ResourceError::operation(ResourceErrorKind::Invalid));
            return;
        };
        let Some(id) = parse_id::<R>(&edit.key) else {
            self.reload(ctx).await;
            notify_error(ctx, &ResourceError::operation(ResourceErrorKind::Invalid));
            return;
        };
        // 选回同一个值不写库：不调 patch、不重载、不提示「已保存」，也不多出一条审计记录。
        if self.unchanged_inline_value(&edit) {
            return;
        }
        let slots = R::procedures();
        let inline_proc = table_def.column_inline_procedure(&edit.column).or_else(|| {
            slots
                .as_ref()
                .and_then(|s| s.inline_action_procedure(&edit.column))
        });
        let inline_action = table_def
            .column_inline_action(&edit.column)
            .map(str::to_owned);
        let Some(patch) = self.build_inline_patch(&edit, ctx).await else {
            return;
        };
        let (outcome, success_notice) = if let Some(proc_name) = inline_proc {
            let require_update = slots
                .as_ref()
                .is_none_or(|s| s.access.is_some() || s.update.is_some());
            let mut auth = Ok(());
            if require_update {
                auth = authorize(
                    self.resource.as_ref(),
                    ctx.viewer(),
                    Some(&id),
                    ResourceOperation::Update,
                )
                .await
                .map(drop);
            }
            if auth.is_ok() {
                auth = admit_live_procedure(ctx, proc_name, std::slice::from_ref(&edit.key)).await;
            }
            let res = match auth {
                Ok(()) => call_slot_with_id(ctx, proc_name, &patch, &id).await,
                Err(error) => Err(error),
            };
            (res, None)
        } else if let Some(action_name) = &inline_action {
            self.run_inline_action(action_name, &id, &edit.key, &patch, ctx)
                .await
        } else {
            let require_update = slots
                .as_ref()
                .is_none_or(|s| s.access.is_some() || s.update.is_some() || s.patch.is_none());
            let mut auth = Ok(());
            if require_update {
                auth = authorize(
                    self.resource.as_ref(),
                    ctx.viewer(),
                    Some(&id),
                    ResourceOperation::Update,
                )
                .await
                .map(drop);
            }
            if auth.is_ok() {
                if let Some(patch_proc) = slots.as_ref().and_then(|s| s.patch_procedure()) {
                    auth = admit_live_procedure(ctx, patch_proc, std::slice::from_ref(&edit.key))
                        .await;
                }
            }
            let res = match auth {
                Ok(()) => {
                    self.resource
                        .inline_edit(ctx.viewer(), &id, &edit.column, &patch)
                        .await
                }
                Err(error) => Err(error),
            };
            (res, None)
        };
        if outcome.is_ok() {
            let op = inline_action.as_deref().unwrap_or("update");
            audit::record_mutation::<R>(ctx.viewer(), op, [id.to_string()], &patch).await;
        }
        self.reload(ctx).await;
        match outcome {
            Ok(()) if !self.take_operation_feedback(ctx.viewer()) => {
                let message = success_notice.unwrap_or_else(|| {
                    let resource = R::localized_label(&ctx).into();
                    i18n::text(&ctx, "fly-saved", &[("resource", resource)])
                });
                ctx.notify("success", message);
            }
            Ok(()) => {}
            Err(error) => {
                self.clear_pending_feedback(ctx.viewer());
                notify_error(ctx, &error);
                denied::report::<R>(&error, "update", [id.to_string()]).await;
            }
        }
    }

    /// 行内编辑提交的值与列表加载时这一行的值相同。下拉提交的是选项字符串，数字与布尔列按文本形式比较。
    fn unchanged_inline_value(&self, edit: &TableEdit) -> bool {
        let Some(current) = self
            .table
            .find_record(&edit.key)
            .and_then(|record| crate::store::get_path(record.value(), &edit.column).cloned())
        else {
            return false;
        };
        current == edit.value
            || scalar_text(&current).is_some_and(|text| Some(text) == scalar_text(&edit.value))
    }

    async fn build_inline_patch(
        &mut self,
        edit: &TableEdit,
        ctx: &mut EventCtx<'_>,
    ) -> Option<Value> {
        let mut candidate = self
            .table
            .find_record(&edit.key)
            .map(|record| record.value().clone())
            .unwrap_or_else(|| Value::Object(Map::new()));
        crate::sdui::schema::dehydrate::set_path(&mut candidate, &edit.column, edit.value.clone());
        let field_errors =
            R::validator().run_localized(&candidate, ctx.viewer(), RenderOperation::Event, &*ctx);
        if let Some(message) = field_errors
            .get(&edit.column)
            .and_then(|messages| messages.first())
        {
            self.reload(ctx).await;
            notify_error(ctx, &ResourceError::invalid(message.clone()));
            return None;
        }
        let in_form = R::form()
            .field_names()
            .iter()
            .any(|name| name == &edit.column);
        let dehydrated = R::dehydrator().apply_as(&candidate, ctx.viewer(), RenderOperation::Event);
        let value = match crate::store::get_path(&dehydrated, &edit.column).cloned() {
            Some(value) => value,
            None if !in_form => edit.value.clone(),
            None => {
                self.reload(ctx).await;
                notify_error(ctx, &ResourceError::operation(ResourceErrorKind::Denied));
                denied::refused::<R>("update", [edit.key.clone()]).await;
                return None;
            }
        };
        let mut patch = Value::Object(Map::new());
        crate::sdui::schema::dehydrate::set_path(&mut patch, &edit.column, value);
        if let Some(version_field) = R::version_field() {
            // 版本化资源必须使用列表加载时记录的行级版本基线，绝不在编辑期现查 find() 覆盖并发修改。
            let Some(version) = self
                .table
                .find_record(&edit.key)
                .and_then(|record| record.value().get(version_field))
                .filter(|value| !value.is_null())
                .cloned()
            else {
                self.reload(ctx).await;
                notify_error(ctx, &ResourceError::version_conflict());
                return None;
            };
            if let Value::Object(map) = &mut patch {
                map.insert(version_field.to_owned(), version);
            }
        }
        Some(patch)
    }

    async fn run_inline_action(
        &self,
        action_name: &str,
        id: &R::Id,
        key: &str,
        patch: &Value,
        ctx: &EventCtx<'_>,
    ) -> (Result<(), ResourceError>, Option<String>) {
        let declared = R::actions().into_iter().find(|a| a.name() == action_name);
        let notice = declared.as_ref().map(|a| a.success_text(&ctx));
        if let Some(proc_name) = declared.as_ref().and_then(|a| a.bound_procedure()) {
            let res =
                match admit_live_procedure(ctx, proc_name, std::slice::from_ref(&key.to_owned()))
                    .await
                {
                    Ok(()) => call_slot_with_id(ctx, proc_name, patch, id).await,
                    Err(error) => Err(error),
                };
            return (res, notice);
        }
        let allowed = match self
            .resource
            .authorize_action(ctx.viewer(), action_name, Some(id))
            .await
        {
            Ok(true) => Ok(()),
            Ok(false) => Err(ResourceError::builtin(
                ResourceErrorKind::Denied,
                "fly-action-denied",
            )),
            Err(error) => Err(error),
        };
        let res = match allowed {
            Ok(()) => {
                let target = ActionTarget::Record(id.clone());
                self.resource
                    .run_action(ctx.viewer(), action_name, &target, patch)
                    .await
            }
            Err(error) => Err(error),
        };
        (res, notice)
    }
}

fn allows_update(row_access: &BTreeMap<String, ResourceAccess>, key: &str) -> bool {
    row_access
        .get(key)
        .is_some_and(|access| access.allows(ResourceOperation::Update))
}

pub(super) fn parse_id<R: ResourceContract>(key: &str) -> Option<R::Id> {
    key.parse::<R::Id>().ok().filter(|id| id.to_string() == key)
}

pub(super) fn event_schema_ctx<'a>(ctx: &'a EventCtx<'_>) -> ClosureCtx<'a> {
    static ERRORS: BTreeMap<String, Vec<String>> = BTreeMap::new();
    static STATE: std::sync::LazyLock<Value> =
        std::sync::LazyLock::new(|| Value::Object(Map::new()));
    ClosureCtx::for_render(&ERRORS, &STATE, ctx.viewer(), RenderOperation::Event, false)
        .with_language(ctx.locale(), ctx.catalog())
}

async fn call_slot_with_id<I: std::fmt::Display>(
    ctx: &EventCtx<'_>,
    procedure: &'static str,
    patch: &Value,
    id: &I,
) -> Result<(), ResourceError> {
    let input = slots::with_id(patch, id);
    ctx.procedures()?.call(procedure, input).await?;
    Ok(())
}

fn scalar_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}
