//! 复式账本分片运行时核心参数定义。

use std::time::Duration;

/// 账本运行时核心参数。
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct LedgerRuntimeConfig {
    pub batch_size: usize,
    pub batch_wait: Duration,
    pub hot_window_limit: usize,
    pub max_linked_chain: usize,
}

impl Default for LedgerRuntimeConfig {
    fn default() -> Self {
        Self {
            batch_size: 64,
            batch_wait: Duration::from_millis(2),
            hot_window_limit: 100_000,
            max_linked_chain: 64,
        }
    }
}

impl LedgerRuntimeConfig {
    pub(crate) const fn from_parts(
        batch_size: usize,
        batch_wait: Duration,
        hot_window_limit: usize,
        max_linked_chain: usize,
    ) -> Self {
        Self {
            batch_size,
            batch_wait,
            hot_window_limit,
            max_linked_chain,
        }
    }
}
