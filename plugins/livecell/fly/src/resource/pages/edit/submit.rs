//! 编辑页的两个写操作：保存与删除。

use super::EditPage;
use crate::i18n;
use crate::resource::feedback::form_write_error;
use crate::resource::{ResourceContract, ResourceOperation};
use kxed_livecell_sdui::EventCtx;
use serde_json::Value;

impl<R: ResourceContract> EditPage<R> {
    pub(super) async fn save(&mut self, ctx: &mut EventCtx<'_>) {
        self.form_error = None;
        let Some(id) = self.id.clone() else {
            return;
        };
        let validator = R::validator();
        let dehydrator = R::dehydrator();
        let submitted = self
            .form
            .submit_localized(&validator, &dehydrator, ctx, &self.locale);
        let Some(data) = submitted else {
            return;
        };
        let outcome = self.resource.update(ctx.viewer(), &id, &data).await;
        match outcome {
            Ok(()) => {
                merge_saved(&mut self.record, data);
                // 保存后的记录就是新的基准，离开守卫随之解除。
                self.form.fill(self.record.clone());
                let saved = i18n::text(
                    self.catalog.as_deref(),
                    &self.locale,
                    "fly-saved",
                    &[("resource", R::localized_label(&self.locale).into())],
                );
                ctx.notify("success", saved);
            }
            Err(error) => {
                let catalog = self.catalog.as_deref();
                self.form_error = form_write_error(ctx, catalog, &self.locale, &error);
            }
        }
    }

    pub(super) async fn delete(&mut self, ctx: &mut EventCtx<'_>) {
        self.form_error = None;
        let catalog = self.catalog.as_deref();
        if !self.deletable || !self.access.allows(ResourceOperation::Delete) {
            let denied = i18n::text(catalog, &self.locale, "fly-operation-denied", &[]);
            self.form_error = Some(denied);
            return;
        }
        let Some(id) = self.id.clone() else {
            return;
        };
        let outcome = self.resource.delete(ctx.viewer(), &id).await;
        match outcome {
            Ok(()) => {
                let deleted = i18n::text(
                    self.catalog.as_deref(),
                    &self.locale,
                    "fly-deleted",
                    &[("resource", R::localized_label(&self.locale).into())],
                );
                ctx.notify("success", deleted);
                ctx.navigate(self.routes.index());
            }
            Err(error) => {
                let message = error.localized_message(self.catalog.as_deref(), &self.locale);
                self.form_error = Some(message);
            }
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
