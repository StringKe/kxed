//! 复式账本异步运行时：分片 Actor、攒批提交器、归属放置 SPI 与对外统一服务入口。

mod committer;
mod error;
mod recovery;
mod service;
mod shard;
mod spi;

pub use committer::GroupCommitter;
pub use error::LedgerError;
pub use service::{LedgerRuntimeConfig, LedgerService};
pub use spi::{
    InstalledLedgerPlacement, LedgerOwnership, LedgerPlacement, LocalLedgerPlacement,
};
