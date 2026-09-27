use super::{ActionScope, ActionState, ActionTarget, ResourceAction};
use crate::resource::access::authorize_bounded;
use crate::{ResourceContract, ResourceError};
use kxed_livecell_sdui::table::MAX_PER_PAGE;
use kxed_livecell_sdui::{ComponentEvent, ComponentOperation, EventContext};
use serde_json::Value;
use std::collections::BTreeSet;

impl ActionState {
    /// None 表示不归 Resource action 处理；false 包含授权、校验或业务失败。
    pub async fn dispatch<R: ResourceContract>(
        &mut self,
        resource: &R,
        event: &ComponentEvent,
        context: &mut EventContext<'_>,
        selection_stale: bool,
    ) -> Option<bool> {
        let ComponentOperation::Call { params, .. } = &event.operation else {
            return None;
        };
        let action = self
            .actions
            .iter()
            .find(|action| event.target == action.method())?;
        let result = self
            .execute(resource, action, params, context, selection_stale)
            .await;
        match result {
            Ok(true) => {
                context.notify("success", "Action completed");
                Some(true)
            }
            Ok(false) => Some(false),
            Err(error) => {
                context.notify(error.level(), error.message());
                Some(false)
            }
        }
    }

    async fn execute<R: ResourceContract>(
        &self,
        resource: &R,
        action: &ResourceAction,
        params: &[Value],
        context: &mut EventContext<'_>,
        selection_stale: bool,
    ) -> Result<bool, ResourceError> {
        let (target, key) = self.target::<R>(action, params, selection_stale)?;
        let ids: Vec<Option<&R::Id>> = match &target {
            ActionTarget::Page => vec![None],
            ActionTarget::Record(id) => vec![Some(id)],
            ActionTarget::Bulk(ids) => ids.iter().map(Some).collect(),
        };
        let viewer = context.viewer();
        let granted = authorize_bounded(
            ids.into_iter()
                .map(|id| resource.authorize_action(viewer, &action.name, id)),
        )
        .await?;
        if granted.contains(&false) {
            return Err(denied());
        }
        let Some(form) = self.forms.get(&key) else {
            return Err(denied());
        };
        let Some(data) = form.submit(&action.validator, &action.dehydrator, context) else {
            return Ok(false);
        };
        if let Err(error) = resource
            .run_action(context.viewer(), &action.name, &target, &data)
            .await
        {
            context.invalidate(kxed_livecell_sdui::modal_scope(&key), error.message());
            return Err(error);
        }
        Ok(true)
    }

    fn target<R: ResourceContract>(
        &self,
        action: &ResourceAction,
        params: &[Value],
        selection_stale: bool,
    ) -> Result<(ActionTarget<R::Id>, String), ResourceError> {
        match (action.scope, params) {
            (ActionScope::Page, []) => Ok((ActionTarget::Page, action.key(None))),
            (ActionScope::Record, [Value::String(raw)]) => {
                let id = self.record_id::<R>(raw)?;
                Ok((ActionTarget::Record(id), action.key(Some(raw))))
            }
            (ActionScope::Bulk, [Value::Array(raw)]) if self.bulk && !selection_stale => {
                if raw.is_empty() || raw.len() > MAX_PER_PAGE as usize {
                    return Err(denied());
                }
                let mut seen = BTreeSet::new();
                let mut ids = Vec::with_capacity(raw.len());
                for raw in raw {
                    let raw = raw.as_str().ok_or_else(denied)?;
                    if !seen.insert(raw) {
                        return Err(denied());
                    }
                    ids.push(self.record_id::<R>(raw)?);
                }
                Ok((ActionTarget::Bulk(ids), action.key(None)))
            }
            _ => Err(denied()),
        }
    }

    fn record_id<R: ResourceContract>(&self, raw: &str) -> Result<R::Id, ResourceError> {
        if !self.records.contains(raw) {
            return Err(denied());
        }
        let id = raw.parse::<R::Id>().map_err(|_| denied())?;
        if id.to_string() != raw {
            return Err(denied());
        }
        Ok(id)
    }
}

fn denied() -> ResourceError {
    ResourceError::denied("This action is not allowed")
}
