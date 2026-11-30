//! 公平随机与抽签：[`shuffle`] 与 [`pick_without_replacement`] 用操作系统随机源做无偏抽取，[`Commitment`] 与 [`Reveal`] 给需要事后公开核对的抽取做 commit-reveal 见证。合同见 README。
//!
//! ```
//! use kxed_plugins::draw::{Commitment, Seed};
//!
//! let deck: Vec<u8> = (0..52).collect();
//! let (commitment, reveal) = Commitment::new(Seed::random()?);
//! let published = commitment.to_string();
//! let hand = reveal.pick_without_replacement(&deck, 3)?;
//! let checked: Commitment = published.parse()?;
//! checked.verify(&reveal, &deck, &hand)?;
//! # Ok::<(), kxed_plugins::draw::DrawError>(())
//! ```

mod commitment;
mod error;
mod stream;

pub use commitment::{Commitment, Reveal, Seed};
pub use error::DrawError;
pub use stream::{EntropySource, OsEntropy};

/// 用操作系统随机源原地洗牌，每种排列的概率相同。
pub fn shuffle<T>(items: &mut [T]) -> Result<(), DrawError> {
    shuffle_with(items, &mut OsEntropy)
}

/// 用指定熵源原地洗牌，每种排列的概率相同；熵源故障时直接返回 [`DrawError::Entropy`]。
pub fn shuffle_with<T>(
    items: &mut [T],
    source: &mut (impl EntropySource + ?Sized),
) -> Result<(), DrawError> {
    stream::shuffle_in_place(&mut stream::EntropyStream::new(source), items)
}

/// 用操作系统随机源从 `pool` 不放回抽 `wanted` 项，每个大小为 `wanted` 的有序组合概率相同；结果按抽出的先后排列，`wanted` 超过池子大小时返回 `PoolTooSmall`。
pub fn pick_without_replacement<T: Clone>(pool: &[T], wanted: usize) -> Result<Vec<T>, DrawError> {
    pick_without_replacement_with(pool, wanted, &mut OsEntropy)
}

/// 用指定熵源从 `pool` 不放回抽 `wanted` 项；行为与 [`pick_without_replacement`] 一致，熵源故障时直接返回错误。
pub fn pick_without_replacement_with<T: Clone>(
    pool: &[T],
    wanted: usize,
    source: &mut (impl EntropySource + ?Sized),
) -> Result<Vec<T>, DrawError> {
    stream::prefix(&mut stream::EntropyStream::new(source), pool, wanted)
}

/// 从指定熵源抽取 `len` 字节原始随机数据，供上层统计检测或外部随机源适配使用。
pub fn draw_bytes_with(
    len: usize,
    source: &mut (impl EntropySource + ?Sized),
) -> Result<Vec<u8>, DrawError> {
    let mut bytes = vec![0u8; len];
    source.fill_bytes(&mut bytes)?;
    Ok(bytes)
}

#[cfg(doctest)]
mod readme_examples {}
