//! 详情页子区域协调：`view_content` 与传统 `embedded_relations` 的挂载、事件分流、父子刷新与开发期漏项诊断。

use super::ViewPage;
use crate::fly::resource::ResourceContract;
use crate::sdui::{ComponentEvent, EventCtx, LiveResult, MountCtx};
use serde_json::Value;

impl<R: ResourceContract> ViewPage<R> {
    pub(super) async fn mount_children(&mut self, id: R::Id, ctx: &mut MountCtx<'_>) -> LiveResult {
        if let Some(content) = self
            .resource
            .view_content(&self.record)
            .filter(|c| !c.is_empty())
        {
            if self.relations.is_empty() {
                for rel in self.resource.embedded_relations() {
                    self.relations.push(rel);
                }
            }
            self.view_content
                .mount(content, self.relations.definitions(), id, ctx)
                .await
        } else {
            self.view_content.clear();
            self.relations.mount(id, ctx).await
        }
    }

    pub(super) async fn dispatch_child_update(
        &mut self,
        event: ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        if self.view_content.is_active() {
            if self.view_content.owns_event(&event) {
                let _ = self.view_content.dispatch_event(event, ctx).await?;
            }
        } else if !self.relations.is_empty() {
            self.relations.dispatch_event(event, ctx).await?;
        }
        Ok(())
    }

    pub(super) async fn dispatch_child_call(
        &mut self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult<Option<bool>> {
        if self.view_content.is_active() && self.view_content.owns_event(event) {
            return self.view_content.dispatch_event(event.clone(), ctx).await;
        }
        if !self.view_content.is_active() && self.relations.owns_call_target(&event.target) {
            let mutates =
                event.target.starts_with("fly_action:") || event.target.starts_with("fly_delete:");
            if self.relations.dispatch_event(event.clone(), ctx).await? {
                return Ok(Some(mutates));
            }
        }
        Ok(None)
    }

    pub(super) fn sync_view_content_after_reload(&mut self) {
        if self.view_content.is_active() {
            let updated = self.resource.view_content(&self.record);
            self.view_content.update_content(updated);
        }
    }

    pub(super) async fn refresh_children_after_parent_mutation(
        &mut self,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult {
        if self.view_content.is_active() {
            let updated = self.resource.view_content(&self.record);
            self.view_content
                .refresh_after_parent_mutation(updated, ctx)
                .await
        } else {
            self.relations.refresh_after_parent_mutation(ctx).await
        }
    }
}

pub(super) fn warn_undeclared_detail_fields<R: ResourceContract>(_raw: &Value, _projected: &Value) {
    #[cfg(debug_assertions)]
    {
        let report = crate::fly::resource::diagnose_detail_value::<R>(_raw, _projected);
        if report.has_missing_declarations() {
            tracing::warn!(
                target: "kxed::livecell",
                resource = %report.resource,
                undeclared = ?report.undeclared_fields(),
                bool_fallback_risk = ?report.bool_fallback_fields(),
                "detail() references fields dropped by record_value projection; declare them via detail_fields() or infolist()"
            );
        }
    }
}
