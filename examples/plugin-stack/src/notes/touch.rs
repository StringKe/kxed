use super::entity;
use kxed::prelude::*;
use kxed_plugin_seaorm::sea_orm::{ActiveModelTrait, DatabaseConnection, IntoActiveModel};
use kxed_plugin_seaorm::DbError;

/// 写入发生在 Task handler 内：runtime 以提交时的操作者（`TaskCtx::actor()`）为作用域运行 handler，
/// `before_save` 因此把 updated_* 记为发起请求的用户，而不是领取任务的 scheduler。
#[task(output = (), max_input = 64, max_result = 256)]
pub(crate) struct TouchNote {
    pub(crate) id: i64,
}

impl NormalTask for TouchNote {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let db = ctx.app().require_state::<DatabaseConnection>()?;
        let note: entity::Model = super::visible(&db, self.id).await?;
        note.into_active_model()
            .update(&*db)
            .await
            .map_err(DbError::from)?;
        Ok(())
    }
}
