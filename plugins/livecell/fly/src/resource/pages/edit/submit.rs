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
        let Some(data) = self.form.submit(&validator, &dehydrator, ctx) else {
            return;
        };
        let outcome = self.resource.update(ctx.viewer(), &id, &data).await;
        match outcome {
            Ok(()) => {
                merge_saved(&mut self.record, data);
                // 保存后的记录就是新的基准，离开守卫随之解除。
                self.form.fill(self.record.clone());
                let resource = R::localized_label(ctx.locale()).into();
                let saved = i18n::text(&*ctx, "fly-saved", &[("resource", resource)]);
                ctx.notify("success", saved);
            }
            Err(error) => self.form_error = form_write_error(ctx, &error),
        }
    }

    pub(super) async fn delete(&mut self, ctx: &mut EventCtx<'_>) {
        self.form_error = None;
        if !self.deletable || !self.access.allows(ResourceOperation::Delete) {
            self.form_error = Some(i18n::text(&*ctx, "fly-operation-denied", &[]));
            return;
        }
        let Some(id) = self.id.clone() else {
            return;
        };
        let outcome = self.resource.delete(ctx.viewer(), &id).await;
        match outcome {
            Ok(()) => {
                let resource = R::localized_label(ctx.locale()).into();
                let deleted = i18n::text(&*ctx, "fly-deleted", &[("resource", resource)]);
                ctx.notify("success", deleted);
                ctx.navigate(self.routes.index());
            }
            Err(error) => self.form_error = Some(error.localized_message(&*ctx)),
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
