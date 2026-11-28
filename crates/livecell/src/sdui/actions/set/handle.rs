use super::{key_text, ActionOutcome, ActionPlacement, ActionSet, Entry};
use crate::sdui::schema::{ClosureCtx, Dehydrator};
use crate::sdui::table::TableState;
use crate::sdui::{
    modal_field, modal_scope, ComponentEvent, ComponentOperation, EventCtx, FormState, LiveError,
    LiveErrorKind, LiveResult, RenderOperation,
};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

/// 本次调用的目标：modal key、求值根与 input 里由服务端决定的部分。
struct Target {
    key: String,
    root: Value,
    input: Map<String, Value>,
}

impl ActionSet {
    /// 不归本组 action 的事件返回 `Ignored`。伪造的隐藏、禁用或无权动作与不在快照内的行 key 是 403 `Forbidden`，不调用 procedure；procedure 自己的 401、403 同样原样返回，字段错误写到 modal 或表单字段上，modal 因此保持打开。
    pub async fn handle(
        &self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
        table: &TableState,
    ) -> LiveResult<ActionOutcome> {
        let ComponentOperation::Call { params, .. } = &event.operation else {
            return Ok(ActionOutcome::Ignored);
        };
        let Some(entry) = self.entries.iter().find(|entry| entry.name == event.target) else {
            return Ok(ActionOutcome::Ignored);
        };
        let target = self.target(entry, params, ctx, table).await?;
        let viewer = ctx.viewer().clone();
        let errors = BTreeMap::new();
        let closures = ClosureCtx::for_render(
            &errors,
            &target.root,
            &viewer,
            RenderOperation::Event,
            false,
        );
        let chrome = entry.action.chrome();
        if !chrome.is_rendered(&closures) || chrome.disabled.get(&closures) {
            return Err(denied());
        }
        let modal = entry.action.modal_form();
        let mut input = match (&modal, entry.placement) {
            (Some(form), _) => {
                let values = FormState::scoped(modal_scope(&target.key)).current(ctx.fields());
                match Dehydrator::from_schema(form.clone()).apply_as(
                    &values,
                    &viewer,
                    RenderOperation::Event,
                ) {
                    Value::Object(fields) => fields,
                    _ => Map::new(),
                }
            }
            (None, ActionPlacement::Page) => match entry
                .action
                .call()
                .and_then(|call| call.input.as_ref())
                .map(|input| input.get(&closures))
            {
                Some(Value::Object(fields)) => fields,
                _ => Map::new(),
            },
            (None, _) => Map::new(),
        };
        input.extend(target.input);
        let label = chrome.label_text(&closures);
        let success = entry
            .action
            .call()
            .and_then(|call| call.success.as_ref())
            .map(|text| text.get(&closures));
        let called = ctx
            .procedures()?
            .call(entry.procedure, Value::Object(input))
            .await;
        let error = match called {
            Ok(_) => {
                let text = success.unwrap_or_else(|| {
                    crate::sdui::i18n::builtin().text_with(
                        &*ctx,
                        "sdui-action-completed",
                        &[("action", label.into())],
                    )
                });
                ctx.notify("success", text);
                return Ok(ActionOutcome::Done);
            }
            Err(error) if matches!(error.kind(), LiveErrorKind::Forbidden) => return Err(error),
            Err(error) => error,
        };
        let has_modal = modal.is_some();
        for (field, messages) in error.fields() {
            let path = if has_modal {
                modal_field(&target.key, field)
            } else {
                field.clone()
            };
            for message in messages {
                ctx.add_error(path.clone(), message.clone());
            }
        }
        match (has_modal, error.fields().is_empty()) {
            (true, true) => ctx.add_error(modal_scope(&target.key), error.message().to_owned()),
            (true, false) => {}
            (false, _) => ctx.notify("danger", error.message().to_owned()),
        }
        Ok(match error.kind() {
            LiveErrorKind::NotFound => ActionOutcome::Reload,
            _ => ActionOutcome::Failed,
        })
    }

    /// 放行结果在事件到达时重新向 procedure 取，不读 `collect` 时的缓存：渲染之后被撤销的权限或被改走的记录在这里就是 403。
    async fn target(
        &self,
        entry: &Entry,
        params: &[Value],
        ctx: &EventCtx<'_>,
        table: &TableState,
    ) -> LiveResult<Target> {
        let procedures = ctx.procedures()?;
        match entry.placement {
            ActionPlacement::Row => {
                let [raw] = params else { return Err(denied()) };
                let key = key_text(raw).ok_or_else(denied)?;
                let record = self.snapshot.get(&key).ok_or_else(denied)?;
                let decided = procedures
                    .admit_many(entry.procedure, vec![record[&self.key_field].clone()])
                    .await?;
                if !decided.first().copied().unwrap_or(false) {
                    return Err(denied());
                }
                let mut input = Map::new();
                input.insert(self.key_field.clone(), record[&self.key_field].clone());
                Ok(Target {
                    key: format!("{}:{key}", entry.name),
                    root: record.clone(),
                    input,
                })
            }
            ActionPlacement::Bulk => {
                let selected = table.selection(ctx.field_store());
                let ids: Vec<Value> = selected
                    .iter()
                    .filter_map(|key| self.snapshot.get(key))
                    .map(|record| record[&self.key_field].clone())
                    .collect();
                if ids.is_empty() || !procedures.admit(entry.procedure).await? {
                    return Err(denied());
                }
                let root = json!({"selected": selected, "count": ids.len(), "available": self.snapshot.len()});
                let input = Map::from_iter([("ids".to_owned(), Value::Array(ids))]);
                Ok(Target {
                    key: entry.name.clone(),
                    root,
                    input,
                })
            }
            _ => {
                if !params.is_empty() || !procedures.admit(entry.procedure).await? {
                    return Err(denied());
                }
                Ok(Target {
                    key: entry.name.clone(),
                    root: json!({}),
                    input: Map::new(),
                })
            }
        }
    }
}

fn denied() -> LiveError {
    LiveError::forbidden("You do not have permission to do this.")
}
