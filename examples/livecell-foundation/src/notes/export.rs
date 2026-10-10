//! 页面动作提交持久 Task：`Notes` 在 `App::run` 之前构造，经 `LivecellAppCtx` 在 LivecellPlugin
//! start 之后取得 `AppCtx`。Task handler 从 AppState 取同一份集合，`main` 用 `App::provide` 放入。

use super::Notes;
use kxed::plugins::livecell::fly::ResourceError;
use kxed::prelude::*;
use kxed::task::TaskHandle;

#[derive(Serialize, Deserialize)]
pub(crate) struct ExportNotes;

#[task]
impl NormalTask for ExportNotes {
    async fn run(self, ctx: &TaskCtx) -> Result<u64, AppErr> {
        let notes = ctx.require_state::<Notes>()?;
        Ok(notes.record_export())
    }
}

impl Notes {
    /// 只排队、不等结果：导出耗时不该占住页面事件，完成后结果作为一条便签出现在列表里。
    pub(crate) async fn export(&self) -> Result<TaskHandle<ExportNotes>, ResourceError> {
        Ok(self
            .app
            .call(|app| async move { app.submit(ExportNotes).await })
            .await?)
    }

    fn record_export(&self) -> u64 {
        let mut data = self.data();
        let total = data.rows.len() as u64;
        data.insert(
            format!("Export of {total} notes"),
            "Written by the ExportNotes task".to_owned(),
        );
        total
    }
}
