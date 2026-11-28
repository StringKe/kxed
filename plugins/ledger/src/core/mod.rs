//! 纯同步、零浮点、零外部 I/O 的复式账本状态机与局内子账本。

pub mod account;
pub mod engine;
pub mod policy;
pub mod result;
pub mod session;
pub mod transfer;

#[cfg(test)]
mod tests;

pub use account::{Account, AccountFlags};
pub use engine::{LedgerConfig, LedgerEngine, PendingState, StoredTransfer};
pub use policy::{AllowAllPolicy, LedgerPolicy};
pub use result::{
    CommittedBatch, CommittedTransfer, CreateAccountResult, CreateTransferResult, RefundDelta,
    ResolvedPending, TombstoneRecord, TrialBalance,
};
pub use session::{
    SeatBalance, SessionCheckpoint, SessionError, SessionLedger, SettlementEntry,
};
pub use transfer::{Transfer, TransferFlags, TransferStatus};
