//! 公平随机与抽签：[`shuffle`] 与 [`pick_without_replacement`] 用操作系统随机源做无偏抽取，[`Commitment`] 与 [`Reveal`] 给需要事后公开核对的抽取做 commit-reveal 见证。合同见 README。
//!
//! ```
//! use kxed_plugin_draw::{Commitment, Seed};
//!
//! let deck: Vec<u8> = (0..52).collect();
//! let (commitment, reveal) = Commitment::new(Seed::random()?);
//! let published = commitment.to_string();
//! let hand = reveal.pick_without_replacement(&deck, 3)?;
//! let checked: Commitment = published.parse()?;
//! checked.verify(&reveal, &deck, &hand)?;
//! # Ok::<(), kxed_plugin_draw::DrawError>(())
//! ```

#![cfg_attr(docsrs, feature(doc_cfg))]

mod commitment;
mod error;
mod stream;

pub use commitment::{Commitment, Reveal, Seed};
pub use error::DrawError;

/// 用操作系统随机源原地洗牌，每种排列的概率相同。
pub fn shuffle<T>(items: &mut [T]) -> Result<(), DrawError> {
    stream::shuffle_in_place(&mut stream::OsStream::new(), items)
}

/// 用操作系统随机源从 `pool` 不放回抽 `wanted` 项，每个大小为 `wanted` 的有序组合概率相同；结果按抽出的先后排列，`wanted` 超过池子大小时返回 `PoolTooSmall`。
pub fn pick_without_replacement<T: Clone>(pool: &[T], wanted: usize) -> Result<Vec<T>, DrawError> {
    stream::prefix(&mut stream::OsStream::new(), pool, wanted)
}

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
