//! 编辑页的两个写操作：保存与删除。

use super::EditPage;
use crate::i18n;
use crate::resource::feedback::{notify_error, report_write_error};
use crate::resource::{ResourceContract, ResourceOperation};
use kxed_livecell_sdui::EventCtx;
use serde_json::Value;

impl<R: ResourceContract> EditPage<R> {
    pub(super) async fn save(&mut self, ctx: &mut EventCtx<'_>) {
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
                let saved = i18n::text(
                    &self.locale,
                    "fly-saved",
                    &[("resource", R::label().into())],
                );
                ctx.notify("success", saved);
            }
            Err(error) => report_write_error(ctx, &self.locale, &error, str::to_string),
        }
    }

    pub(super) async fn delete(&mut self, ctx: &mut EventCtx<'_>) {
        if !self.deletable || !self.access.allows(ResourceOperation::Delete) {
            ctx.notify(
                "warning",
                i18n::text(&self.locale, "fly-operation-denied", &[]),
            );
            return;
        }
        let Some(id) = self.id.clone() else {
            return;
        };
        let outcome = self.resource.delete(ctx.viewer(), &id).await;
        match outcome {
            Ok(()) => {
                let deleted = i18n::text(
                    &self.locale,
                    "fly-deleted",
                    &[("resource", R::label().into())],
                );
                ctx.notify("success", deleted);
                ctx.navigate(self.routes.index());
            }
            Err(error) => notify_error(ctx, &self.locale, &error),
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
