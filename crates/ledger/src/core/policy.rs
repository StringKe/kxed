//! 内存校验阶段同步账务策略钩子，防止误划系统金库或跨科目越权动账。

use super::account::Account;
use super::transfer::Transfer;

/// 业务自定义的同步账务风控策略。
pub trait LedgerPolicy: Send + Sync {
    /// 校验 `(transfer.code, debit.code, credit.code)` 及账户上下文；拒绝时返回业务自定义错误码。
    fn validate_transfer(
        &self,
        transfer: &Transfer,
        debit: &Account,
        credit: &Account,
    ) -> Result<(), u16>;
}

/// 默认放行策略，用于未配置业务科目矩阵的场景。
#[derive(Copy, Clone, Debug, Default)]
pub struct AllowAllPolicy;

impl LedgerPolicy for AllowAllPolicy {
    fn validate_transfer(
        &self,
        _transfer: &Transfer,
        _debit: &Account,
        _credit: &Account,
    ) -> Result<(), u16> {
        Ok(())
    }
}
