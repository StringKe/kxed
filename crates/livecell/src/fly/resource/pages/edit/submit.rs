//! 编辑页的两个写操作：保存与删除。

use super::EditPage;
use crate::fly::i18n;
use crate::fly::panel::PanelDefaults;
use crate::fly::parts::form::PendingSaveConfirm;
use crate::fly::resource::feedback::{delete_refused, form_write_error};
use crate::fly::resource::pages::{AfterUpdate, can_view};
use crate::fly::resource::{
    ACTION_DELETE, ACTION_DISMISS_FEEDBACK, ResourceContract, ResourceError, ResourceOperation,
    audit, denied,
};
use crate::live::SubmitRejectionKind;
use crate::sdui::{EventCtx, MountReason};
use serde_json::Value;

pub(super) const ACTION_RELOAD: &str = "$resource.reload";

impl<R: ResourceContract> EditPage<R> {
    /// 校验并取出提交内容；不通过时字段错误已写回表单，返回 `None`。
    pub(super) async fn submitted(&self, id: &R::Id, ctx: &mut EventCtx<'_>) -> Option<Value> {
        let validator = self
            .resource
            .validator_for(crate::fly::resource::FormScope::Edit);
        let dehydrator = self
            .resource
            .dehydrator_for(crate::fly::resource::FormScope::Edit);
        let Some(mut data) = self.form.submit(&validator, &dehydrator, ctx) else {
            let fields = ctx.error_fields();
            denied::rejected_on(
                &self.resource,
                ctx.viewer(),
                "update",
                SubmitRejectionKind::Validation,
                [id.to_string()],
                fields,
            )
            .await;
            return None;
        };
        PanelDefaults::current().normalize_json_text(&mut data);
        Some(data)
    }

    pub(super) async fn save(&mut self, ctx: &mut EventCtx<'_>) {
        let Some(id) = self.id.clone() else {
            return;
        };
        if self.refresh_pending {
            self.form_error = Some(i18n::text(&ctx, "fly-saved-reload-failed", &[]));
            return;
        }
        self.form_error = None;
        self.pending_confirm = None;
        if self.version.requires_reload() {
            self.form_error = form_write_error(ctx, &ResourceError::version_conflict());
            denied::rejected_on(
                &self.resource,
                ctx.viewer(),
                "update",
                SubmitRejectionKind::VersionConflict,
                [id.to_string()],
                [],
            )
            .await;
            return;
        }
        let Some(mut data) = self.submitted(&id, ctx).await else {
            return;
        };
        let version = R::version_field();
        if let (Some(field), Value::Object(fields)) = (version, &mut data) {
            fields.insert(field.to_owned(), self.version.expected().clone());
        }
        match self
            .resource
            .confirm_update(ctx.viewer(), &id, &self.record, &data)
            .await
        {
            Ok(Some(confirm)) => {
                self.pending_confirm = Some(PendingSaveConfirm::new(confirm, data));
                return;
            }
            Ok(None) => {}
            Err(error) => {
                self.feedback.clear();
                if let Some(store) = self.resource.feedback() {
                    store.clear(ctx.viewer());
                }
                self.form_error = form_write_error(ctx, &error);
                denied::report_on(
                    &self.resource,
                    ctx.viewer(),
                    &error,
                    "update",
                    [id.to_string()],
                )
                .await;
                return;
            }
        }
        self.commit_update(&id, data, version, ctx).await;
    }

    pub(super) async fn commit_update(
        &mut self,
        id: &R::Id,
        data: Value,
        version: Option<&str>,
        ctx: &mut EventCtx<'_>,
    ) {
        let outcome = self.resource.update(ctx.viewer(), id, &data).await;
        if outcome.is_ok() {
            audit::record_mutation::<R>(ctx.viewer(), "update", [id.to_string()], &data).await;
        }
        match outcome {
            Ok(()) if self.opens_view(ctx, id).await => self.leave_for_view(id, data, ctx),
            Ok(()) => {
                let has_feedback = self.feedback.replace_taken(
                    self.resource.feedback(),
                    ctx.viewer(),
                    ACTION_DISMISS_FEEDBACK,
                );
                if self.refresh_form(version, id, &data, ctx).await {
                    self.form.fill(self.record.clone());
                    self.version.saved();
                    self.refresh_pending = false;
                    if !has_feedback {
                        let resource = R::localized_label(&ctx).into();
                        let saved = i18n::text(&ctx, "fly-saved", &[("resource", resource)]);
                        ctx.notify("success", saved);
                    }
                } else {
                    let message = i18n::text(&ctx, "fly-saved-reload-failed", &[]);
                    self.form_error = Some(message.clone());
                    ctx.notify("warning", message);
                }
            }
            Err(error) => {
                self.feedback.clear();
                if let Some(store) = self.resource.feedback() {
                    store.clear(ctx.viewer());
                }
                self.form_error = form_write_error(ctx, &error);
                denied::report_on(
                    &self.resource,
                    ctx.viewer(),
                    &error,
                    "update",
                    [id.to_string()],
                )
                .await;
            }
        }
    }

    async fn opens_view(&self, ctx: &EventCtx<'_>, id: &R::Id) -> bool {
        let after = self
            .after_update
            .unwrap_or_else(|| PanelDefaults::current().current_after_update());
        after == AfterUpdate::View && can_view(&self.resource, ctx.viewer(), id).await
    }

    /// 结果提示与一次性密钥留在存储里不取，由详情页挂载时取走并显示。
    fn leave_for_view(&mut self, id: &R::Id, submitted: Value, ctx: &mut EventCtx<'_>) {
        if let (Value::Object(record), Value::Object(fields)) = (&mut self.record, submitted) {
            record.extend(fields);
        }
        ctx.discard_form_values(std::collections::BTreeSet::new());
        self.form.fill(self.record.clone());
        self.version.saved();
        let has_feedback = self
            .resource
            .feedback()
            .is_some_and(|store| store.has_pending(ctx.viewer()));
        if !has_feedback {
            let resource = R::localized_label(&ctx).into();
            let saved = i18n::text(&ctx, "fly-saved", &[("resource", resource)]);
            ctx.notify("success", saved);
        }
        let view = self.routes.view(&id.to_string());
        ctx.navigate(self.routes.append_return_to(view, &self.list));
    }

    /// 持久化成功后若回读失败，用户通过显式只读刷新重新拉取最新记录，不会重复调用 `update()`。
    pub(super) async fn reload_record(&mut self, ctx: &mut EventCtx<'_>) {
        let Some(id) = self.id.clone() else {
            return;
        };
        let version = R::version_field();
        let Ok(record) = self.resource.find(ctx.viewer(), &id).await else {
            self.form_error = Some(i18n::text(&ctx, "fly-saved-reload-failed", &[]));
            return;
        };
        let fresh = self.resource.edit_record_value(&record);
        let expected = version.map(|field| fresh[field].clone());
        let form_viewer = ctx.viewer().with_fresh_result();
        let Ok(prepared) = self
            .resource
            .mount_form(&form_viewer, MountReason::Remount, fresh)
            .await
        else {
            if let Some(store) = self.resource.feedback() {
                store.clear(&form_viewer);
            }
            self.form_error = Some(i18n::text(&ctx, "fly-saved-reload-failed", &[]));
            return;
        };
        self.feedback.replace_taken(
            self.resource.feedback(),
            &form_viewer,
            ACTION_DISMISS_FEEDBACK,
        );
        ctx.discard_form_values(std::collections::BTreeSet::new());
        self.record = prepared;
        if let Some(expected) = expected {
            self.version.set_expected(expected);
        }
        self.form.fill(self.record.clone());
        self.version.saved();
        self.version.replace_form();
        self.refresh_pending = false;
        self.pending_confirm = None;
        self.form_error = None;
    }

    async fn refresh_form(
        &mut self,
        version: Option<&str>,
        id: &R::Id,
        submitted: &Value,
        ctx: &mut EventCtx<'_>,
    ) -> bool {
        let Ok(record) = self.resource.find(ctx.viewer(), id).await else {
            // 持久化已成功但回读失败：清空已提交草稿与未保存标记，切入受保护只读刷新态。
            ctx.discard_form_values(std::collections::BTreeSet::new());
            self.form.fill(self.record.clone());
            self.version.saved();
            self.version.replace_form();
            self.refresh_pending = true;
            return false;
        };
        let fresh = self.resource.edit_record_value(&record);
        let expected = version.map(|field| fresh[field].clone());
        let form_viewer = ctx.viewer().with_fresh_result();
        let prepared = self
            .resource
            .mount_form(&form_viewer, MountReason::Remount, fresh)
            .await;
        let Ok(prepared) = prepared else {
            if let Some(store) = self.resource.feedback() {
                store.clear(&form_viewer);
            }
            ctx.discard_form_values(std::collections::BTreeSet::new());
            self.form.fill(self.record.clone());
            self.version.saved();
            self.version.replace_form();
            self.refresh_pending = true;
            return false;
        };
        self.feedback.push_taken(
            self.resource.feedback(),
            &form_viewer,
            ACTION_DISMISS_FEEDBACK,
        );
        let preserved = super::version::preserved_cursors(&self.resource, ctx, &prepared);
        let previous = self.form.current(ctx.fields());
        let submitted_changed = submitted.as_object().is_some_and(|fields| {
            fields
                .keys()
                .any(|key| version != Some(key.as_str()) && previous.get(key) != prepared.get(key))
        });
        let store_changed = ctx.field_store().as_object().is_some_and(|fields| {
            fields.keys().any(|key| {
                !key.starts_with('$')
                    && !preserved.contains(key)
                    && version != Some(key.as_str())
                    && previous.get(key) != prepared.get(key)
            })
        });
        if submitted_changed || store_changed {
            // Morph 改默认值时，浏览器可能仍保留用户刚提交的当前值。
            self.version.replace_form();
        }
        // 保存成功后清理已提交的草稿并回填服务端完整记录，版本与表单值一起刷新。
        ctx.discard_form_values(preserved);
        self.record = prepared;
        if let Some(expected) = expected {
            self.version.set_expected(expected);
        }
        true
    }

    pub(super) async fn delete(&mut self, ctx: &mut EventCtx<'_>) {
        self.form_error = None;
        self.pending_confirm = None;
        if !self.deletable
            || !self.resource.supports_delete()
            || !self.access.allows(ResourceOperation::Delete)
        {
            self.form_error = Some(i18n::text(&ctx, "fly-operation-denied", &[]));
            let ids = self.id.as_ref().map(ToString::to_string);
            denied::refused_on(&self.resource, ctx.viewer(), "delete", ids).await;
            return;
        }
        let Some(id) = self.id.clone() else {
            return;
        };
        let outcome = self.resource.delete(ctx.viewer(), &id).await;
        if let Err(error) = &outcome {
            denied::report_on(
                &self.resource,
                ctx.viewer(),
                error,
                "delete",
                [id.to_string()],
            )
            .await;
        }
        match outcome {
            Ok(()) => {
                audit::record_mutation::<R>(ctx.viewer(), "delete", [id.to_string()], &Value::Null)
                    .await;
                let has_feedback = self
                    .resource
                    .feedback()
                    .is_some_and(|store| store.has_pending(ctx.viewer()));
                if !has_feedback {
                    let resource = R::localized_label(&ctx).into();
                    let deleted = i18n::text(&ctx, "fly-deleted", &[("resource", resource)]);
                    ctx.notify("success", deleted);
                }
                ctx.navigate(self.list.clone());
            }
            Err(error) => {
                if let Some(store) = self.resource.feedback() {
                    store.clear(ctx.viewer());
                }
                if !delete_refused(ctx, ACTION_DELETE, &error) {
                    self.form_error = Some(error.localized_message(&ctx));
                }
            }
        }
    }
}
