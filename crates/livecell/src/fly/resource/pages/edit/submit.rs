//! 编辑页的两个写操作：保存与删除。

use super::EditPage;
use crate::fly::i18n;
use crate::fly::resource::feedback::form_write_error;
use crate::fly::resource::{ResourceContract, ResourceError, ResourceOperation};
use crate::sdui::{EventCtx, MountReason};
use serde_json::Value;

impl<R: ResourceContract> EditPage<R> {
    pub(super) async fn save(&mut self, ctx: &mut EventCtx<'_>) {
        self.form_error = None;
        let Some(id) = self.id.clone() else {
            return;
        };
        if self.version.requires_reload() {
            self.form_error = form_write_error(ctx, &ResourceError::version_conflict());
            return;
        }
        let validator = R::validator();
        let dehydrator = R::dehydrator();
        let Some(mut data) = self.form.submit(&validator, &dehydrator, ctx) else {
            return;
        };
        let version = R::version_field();
        if let (Some(field), Value::Object(fields)) = (version, &mut data) {
            fields.insert(field.to_owned(), self.version.expected().clone());
        }
        let outcome = self.resource.update(ctx.viewer(), &id, &data).await;
        match outcome {
            Ok(()) => {
                let refreshed = match version {
                    Some(field) => self.refresh_form(field, &id, &data, ctx).await,
                    None => {
                        merge_saved(&mut self.record, data);
                        true
                    }
                };
                if refreshed {
                    self.form.fill(self.record.clone());
                    self.version.saved();
                }
                let resource = R::localized_label(&ctx).into();
                let saved = i18n::text(&ctx, "fly-saved", &[("resource", resource)]);
                ctx.notify("success", saved);
            }
            Err(error) => self.form_error = form_write_error(ctx, &error),
        }
    }

    async fn refresh_form(
        &mut self,
        field: &str,
        id: &R::Id,
        submitted: &Value,
        ctx: &mut EventCtx<'_>,
    ) -> bool {
        let Ok(record) = self.resource.find(ctx.viewer(), id).await else {
            ctx.navigate(self.edit_url(&id.to_string()));
            return false;
        };
        let fresh = R::record_value(&record);
        let expected = fresh[field].clone();
        let prepared = self
            .resource
            .mount_form(ctx.viewer(), MountReason::Remount, fresh)
            .await;
        let Ok(prepared) = prepared else {
            ctx.navigate(self.edit_url(&id.to_string()));
            return false;
        };
        let previous = self.form.current(ctx.fields());
        let needs_replacement = submitted.as_object().is_some_and(|fields| {
            fields
                .keys()
                .any(|key| key != field && previous.get(key) != prepared.get(key))
        });
        if needs_replacement {
            // Morph 改默认值时，浏览器可能仍保留用户刚提交的当前值。
            self.version.replace_form();
        }
        // 两次写入之间可能读到更新的记录，表单值与版本必须一起刷新。
        ctx.discard_form_values(super::version::preserved_cursors::<R>(ctx, &prepared));
        self.record = prepared;
        self.version.set_expected(expected);
        true
    }

    pub(super) async fn delete(&mut self, ctx: &mut EventCtx<'_>) {
        self.form_error = None;
        if !self.deletable || !self.access.allows(ResourceOperation::Delete) {
            self.form_error = Some(i18n::text(&ctx, "fly-operation-denied", &[]));
            return;
        }
        let Some(id) = self.id.clone() else {
            return;
        };
        let outcome = self.resource.delete(ctx.viewer(), &id).await;
        match outcome {
            Ok(()) => {
                let resource = R::localized_label(&ctx).into();
                let deleted = i18n::text(&ctx, "fly-deleted", &[("resource", resource)]);
                ctx.notify("success", deleted);
                ctx.navigate(self.list.clone());
            }
            Err(error) => self.form_error = Some(error.localized_message(&ctx)),
        }
    }
}

/// 提交面只有表单字段，`id`、归属这类非表单键仍要留在记录里供页头与 `record_label` 使用。
fn merge_saved(record: &mut Value, data: Value) {
    match (record, data) {
        (Value::Object(record), Value::Object(data)) => record.extend(data),
        (record, data) => *record = data,
    }
}
