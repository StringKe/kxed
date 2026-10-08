//! 页面动作提交持久 Task：`Notes` 在 `App::run` 之前构造，经 `LivecellAppCtx` 在 LivecellPlugin
//! start 之后取得 `AppCtx`。Task handler 从 AppState 取同一份集合，`main` 用 `App::provide` 放入。

use super::Notes;
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::livecell::resource_error_of;
use kxed::prelude::*;
use kxed::{tracing, TaskHandle};

#[task(output = u64, max_input = 64, max_result = 64)]
pub(crate) struct ExportNotes;

impl NormalTask for ExportNotes {
    async fn run(self, ctx: &TaskCtx) -> Result<u64, AppErr> {
        let notes = ctx.app().require_state::<Notes>()?;
        Ok(notes.record_export())
    }
}

impl Notes {
    /// 只排队、不等结果：导出耗时不该占住页面事件，完成后结果作为一条便签出现在列表里。
    pub(crate) async fn export(&self) -> Result<TaskHandle<ExportNotes>, ResourceError> {
        let Some(app) = self.app.get() else {
            return Err(ResourceError::failed("Export is not available yet"));
        };
        app.submit(ExportNotes, TaskOptions::default())
            .await
            .map_err(|error| {
                tracing::warn!(%error, "note export was not queued");
                resource_error_of(error)
            })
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
