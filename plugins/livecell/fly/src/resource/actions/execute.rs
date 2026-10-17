use super::{ActionScope, ActionState, ActionTarget, ResourceAction};
use crate::i18n;
use crate::resource::access::authorize_bounded;
use crate::resource::feedback::{add_field_errors, notify_error};
use crate::{ResourceContract, ResourceError, ResourceErrorKind};
use kxed_livecell_sdui::table::MAX_PER_PAGE;
use kxed_livecell_sdui::{modal_field, modal_scope, ComponentEvent, ComponentOperation, EventCtx};
use serde_json::Value;
use std::collections::BTreeSet;

impl ActionState {
    /// None 表示不归 Resource action 处理；false 包含授权、校验或业务失败。
    /// `selection` 是应用这次调用时表格的选中集合，没有表格的页面传 None，批量动作因此一律拒绝。
    pub async fn dispatch<R: ResourceContract>(
        &mut self,
        resource: &R,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
        selection: Option<&[String]>,
    ) -> Option<bool> {
        let ComponentOperation::Call { params, .. } = &event.operation else {
            return None;
        };
        let action = self
            .actions
            .iter()
            .find(|action| event.target == action.method())?;
        let result = self.execute(resource, action, params, ctx, selection).await;
        match result {
            Ok(true) => {
                ctx.notify(
                    "success",
                    i18n::text(
                        self.catalog.as_deref(),
                        &self.locale,
                        "fly-action-completed",
                        &[],
                    ),
                );
                Some(true)
            }
            Ok(false) => Some(false),
            Err(error) => {
                notify_error(ctx, self.catalog.as_deref(), &self.locale, &error);
                Some(false)
            }
        }
    }

    async fn execute<R: ResourceContract>(
        &self,
        resource: &R,
        action: &ResourceAction,
        params: &[Value],
        ctx: &mut EventCtx<'_>,
        selection: Option<&[String]>,
    ) -> Result<bool, ResourceError> {
        let (target, key) = self.target::<R>(action, params, selection)?;
        let ids: Vec<Option<&R::Id>> = match &target {
            ActionTarget::Page => vec![None],
            ActionTarget::Record(id) => vec![Some(id)],
            ActionTarget::Bulk(ids) => ids.iter().map(Some).collect(),
        };
        let viewer = ctx.viewer();
        let granted = authorize_bounded(
            ids.into_iter()
                .map(|id| resource.authorize_action(viewer, &action.name, id)),
        )
        .await?;
        if granted.contains(&false) {
            return Err(self.denied());
        }
        let Some(form) = self.forms.get(&key) else {
            return Err(self.denied());
        };
        let validator = action.submit_validator();
        let dehydrator = action.submit_dehydrator();
        let Some(data) = form.submit_localized(&validator, &dehydrator, ctx, &self.locale) else {
            return Ok(false);
        };
        if let Err(error) = resource
            .run_action(ctx.viewer(), &action.name, &target, &data)
            .await
        {
            let message = error.localized_message(self.catalog.as_deref(), &self.locale);
            match (error.kind(), error.field()) {
                (ResourceErrorKind::Invalid, Some(field)) => {
                    let path = |name: &str| modal_field(&key, name);
                    add_field_errors(ctx, &error, path, field, message);
                }
                _ => ctx.add_error(modal_scope(&key), message),
            }
            return Err(error);
        }
        Ok(true)
    }

    fn target<R: ResourceContract>(
        &self,
        action: &ResourceAction,
        params: &[Value],
        selection: Option<&[String]>,
    ) -> Result<(ActionTarget<R::Id>, String), ResourceError> {
        match (action.scope, params, selection) {
            (ActionScope::Page, [], _) => Ok((ActionTarget::Page, action.key(None))),
            (ActionScope::Record, [Value::String(raw)], _) => {
                let id = self.record_id::<R>(raw)?;
                Ok((ActionTarget::Record(id), action.key(Some(raw))))
            }
            // 批量按钮只表达对当前选中执行，不带 key：渲染时的选中集合可能已被同一次渲染上的勾选改过。
            (ActionScope::Bulk, [], Some(selection)) if self.bulk => {
                if selection.is_empty() || selection.len() > MAX_PER_PAGE as usize {
                    return Err(self.denied());
                }
                let mut seen = BTreeSet::new();
                let mut ids = Vec::with_capacity(selection.len());
                for raw in selection {
                    if !seen.insert(raw) {
                        return Err(self.denied());
                    }
                    ids.push(self.record_id::<R>(raw)?);
                }
                Ok((ActionTarget::Bulk(ids), action.key(None)))
            }
            _ => Err(self.denied()),
        }
    }

    fn record_id<R: ResourceContract>(&self, raw: &str) -> Result<R::Id, ResourceError> {
        if !self.records.contains(raw) {
            return Err(self.denied());
        }
        let id = raw.parse::<R::Id>().map_err(|_| self.denied())?;
        if id.to_string() != raw {
            return Err(self.denied());
        }
        Ok(id)
    }

    fn denied(&self) -> ResourceError {
        let catalog = self.catalog.as_deref();
        ResourceError::denied(i18n::text(catalog, &self.locale, "fly-action-denied", &[]))
    }
}
