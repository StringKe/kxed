//! `AppCtx` 扩展 trait，供 handler、Task 与 Resident 直接获取 [`LedgerService`]。

use std::sync::Arc;

use kxed_core::{AppCtx, AppErr};

use crate::ledger::runtime::LedgerService;

/// 从任意持有 [`AppCtx`] 的上下文获取 [`LedgerService`]；未注册 [`crate::ledger::LedgerPlugin`] 时返回 500 `state_not_registered`。
pub trait AppCtxLedger {
    /// 返回应用注册的 [`LedgerService`] 句柄。
    fn ledger(&self) -> Result<Arc<LedgerService>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxLedger for C {
    #[track_caller]
    fn ledger(&self) -> Result<Arc<LedgerService>, AppErr> {
        self.as_ref().require_state::<LedgerService>()
    }
}
