use super::entity;
use kxed::prelude::*;
use kxed_plugin_seaorm::sea_orm::{ActiveModelTrait, DatabaseConnection, IntoActiveModel};

/// 写入发生在 Task handler 内：runtime 以提交时的操作者（`TaskContext::actor()`）为作用域运行 handler，
/// `before_save` 因此把 updated_* 记为发起请求的用户，而不是领取任务的 scheduler。
#[task(
    mode = "normal",
    output = (),
    error = String,
    max_input = 64,
    max_result = 256,
    kind = 7100
)]
pub(crate) struct TouchNote {
    pub(crate) id: i64,
}

impl NormalTask for TouchNote {
    fn run(self, context: TaskContext) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            let db = context
                .app()
                .state::<DatabaseConnection>()
                .ok_or_else(|| "database unavailable".to_owned())?;
            let note = entity::visible(&db, self.id)
                .await
                .map_err(|error| format!("note lookup failed: {error}"))?
                .ok_or_else(|| "note not found".to_owned())?;
            note.into_active_model()
                .update(&*db)
                .await
                .map_err(|error| format!("note update failed: {error}"))?;
            Ok(())
        })
    }
}
