//! `notes.export` 只把导出排进持久 Task，不等结果。Task handler 从 AppState 取同一份集合，`main` 用 `App::provide` 放入；完成后结果作为一条便签出现在列表里。

use super::Notes;
use kxed::prelude::*;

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
