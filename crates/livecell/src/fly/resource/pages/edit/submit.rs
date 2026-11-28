//! 编辑页的两个写操作：保存与删除。

use super::EditPage;
use crate::fly::i18n;
use crate::fly::resource::feedback::form_write_error;
use crate::fly::resource::{ResourceContract, ResourceOperation};
use crate::sdui::EventCtx;
use serde_json::Value;

impl<R: ResourceContract> EditPage<R> {
    pub(super) async fn save(&mut self, ctx: &mut EventCtx<'_>) {
        self.form_error = None;
        let Some(id) = self.id.clone() else {
            return;
        };
        let validator = R::validator();
        let dehydrator = R::dehydrator();
        let Some(mut data) = self.form.submit(&validator, &dehydrator, ctx) else {
            return;
        };
        let version = R::version_field();
        if let (Some(field), Value::Object(fields)) = (version, &mut data) {
            let seen = self.record.get(field).cloned().unwrap_or(Value::Null);
            fields.insert(field.to_owned(), seen);
        }
        let outcome = self.resource.update(ctx.viewer(), &id, &data).await;
        match outcome {
            Ok(()) => {
                merge_saved(&mut self.record, data);
                if let Some(field) = version {
                    self.refresh_version(field, &id, ctx).await;
                }
                // 保存后的记录就是新的基准，离开守卫随之解除。
                self.form.fill(self.record.clone());
                let resource = R::localized_label(&ctx).into();
                let saved = i18n::text(&ctx, "fly-saved", &[("resource", resource)]);
                ctx.notify("success", saved);
            }
            Err(error) => self.form_error = form_write_error(ctx, &error),
        }
    }

    /// 保存后的版本由存储生成，立即重读更新本地记录版本号，防止连续保存因过期版本号冲突。
    /// 读不到时重进页面，由 mount 给出记录的真实状态。
    async fn refresh_version(&mut self, field: &str, id: &R::Id, ctx: &mut EventCtx<'_>) {
        let found = self.resource.find(ctx.viewer(), id).await;
        match found.map(|record| R::record_value(&record)) {
            Ok(fresh) => {
                if let (Some(version), Value::Object(record)) = (fresh.get(field), &mut self.record)
                {
                    record.insert(field.to_owned(), version.clone());
                }
            }
            Err(_) => ctx.navigate(self.edit_url(&id.to_string())),
        }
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
