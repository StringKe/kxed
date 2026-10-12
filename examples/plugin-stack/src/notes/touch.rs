use super::entity;
use kxed::command::Record;
use kxed::prelude::*;
use kxed_plugin_seaorm::sea_orm::{ActiveModelTrait, IntoActiveModel};
use kxed_plugin_seaorm::AppCtxDatabase;

#[derive(Serialize, Deserialize)]
pub(crate) struct TouchNote {
    pub(crate) id: i64,
}

/// 写入发生在 Task handler 内：runtime 以提交时的操作者（`TaskCtx::actor()`）为作用域运行 handler，
/// `before_save` 因此把 updated_* 记为发起请求的用户，而不是领取任务的 scheduler。
#[task]
impl NormalTask for TouchNote {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let db = ctx.db()?;
        let note: entity::Model = super::visible(&db, self.id).await?;
        note.into_active_model().update(&*db).await?;
        Ok(())
    }
}

/// 提交一次 TouchNote，由服务进程执行。
///
/// 命令进程不领取 Task，也不自动迁移；notes 表由服务进程启动时迁移。
#[derive(Command)]
#[command(name = "notes touch")]
pub(crate) struct TouchNoteCommand {
    /// note 的 id
    id: i64,
}

impl Command for TouchNoteCommand {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let handle = ctx.submit(TouchNote { id: self.id }).await?;
        Ok(Record::new()
            .field("note", self.id)
            .field("task_id", handle.id().to_string())
            .into())
    }
}
