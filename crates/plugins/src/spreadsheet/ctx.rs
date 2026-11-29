use crate::spreadsheet::SpreadsheetConfig;
use kxed_core::{AppCtxAccess, AppErr};
use std::sync::Arc;

/// 为 `AppCtx`、`Ws`、`TaskCtx` 等上下文提供快捷读取 [`SpreadsheetConfig`] 的扩展 trait。
pub trait AppCtxSpreadsheet {
    /// 获取已注册的 [`SpreadsheetConfig`]。
    fn spreadsheet(&self) -> Result<Arc<SpreadsheetConfig>, AppErr>;
}

impl<T: AppCtxAccess + ?Sized> AppCtxSpreadsheet for T {
    fn spreadsheet(&self) -> Result<Arc<SpreadsheetConfig>, AppErr> {
        self.require_state::<SpreadsheetConfig>()
    }
}
