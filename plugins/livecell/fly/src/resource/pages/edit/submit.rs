//! 编辑页的两个写操作：保存与删除。

use super::EditPage;
use crate::resource::feedback::report_write_error;
use crate::resource::{ResourceContract, ResourceOperation};
use kxed_livecell_sdui::EventContext;
use serde_json::Value;

impl<R: ResourceContract> EditPage<R> {
    pub(super) async fn save(&mut self, context: &mut EventContext<'_>) {
        let Some(id) = self.id.clone() else {
            return;
        };
        let Some(data) = self.form.submit(&R::validator(), &R::dehydrator(), context) else {
            return;
        };
        let outcome = self.resource.update(context.viewer(), &id, &data).await;
        match outcome {
            Ok(()) => {
                merge_saved(&mut self.record, data);
                context.notify("success", format!("{} saved", R::label()));
            }
            Err(error) => report_write_error(context, &error, str::to_string),
        }
    }

    pub(super) async fn delete(&mut self, context: &mut EventContext<'_>) {
        if !self.deletable || !self.access.allows(ResourceOperation::Delete) {
            context.notify("warning", "This operation is not allowed");
            return;
        }
        let Some(id) = self.id.clone() else {
            return;
        };
        let outcome = self.resource.delete(context.viewer(), &id).await;
        match outcome {
            Ok(()) => {
                context.notify("success", format!("{} deleted", R::label()));
                context.navigate(self.routes.index());
            }
            Err(error) => context.notify(error.level(), error.message()),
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
