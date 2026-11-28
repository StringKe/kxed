//! search 的 fuzz 入口：过滤值转义（`search_filter_literal`）与外部引擎回包解码（`search_engine_reply`）。

mod engine_reply;
mod filter_literal;

pub use engine_reply::{engine_reply, engine_reply_seeds};
pub use filter_literal::{filter_literal, seeds};
