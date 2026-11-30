use crate::draw::stream::{prefix, shuffle_in_place, EntropySource, OsEntropy, SeedStream};
use crate::draw::DrawError;
use std::fmt;
use std::str::FromStr;

const COMMIT_CONTEXT: &str = "kxed-plugin-draw 2026-11 commitment";

/// 一局的秘密种子，32 字节。开局前只公开它的 [`Commitment`]，结束后公开 [`Reveal`]。
#[derive(Clone, PartialEq, Eq)]
pub struct Seed([u8; 32]);

impl Seed {
    /// 从操作系统随机源取一个种子。
    pub fn random() -> Result<Self, DrawError> {
        Self::from_entropy(&mut OsEntropy)
    }

    /// 从指定熵源取一个 32 字节种子；熵源失败时直接返回错误。
    pub fn from_entropy(source: &mut (impl EntropySource + ?Sized)) -> Result<Self, DrawError> {
        let mut bytes = [0u8; 32];
        source.fill_bytes(&mut bytes)?;
        Ok(Self(bytes))
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
}

/// 公开前种子是秘密，Debug 不输出原值，日志里不会提前泄露结果。
impl fmt::Debug for Seed {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Seed(..)")
    }
}

/// 种子的 blake3 承诺，开局前公开；Display 与 FromStr 是 64 位小写十六进制。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Commitment([u8; 32]);

impl Commitment {
    /// 返回开局前公开的承诺与结束后公开的揭示值；抽取用揭示值的方法进行，结果由种子唯一确定。
    pub fn new(seed: Seed) -> (Self, Reveal) {
        (Self::of(&seed.0), Reveal(seed))
    }

    /// 核对 `result` 正是揭示值从 `pool` 抽出的前 `result.len()` 项，整副洗牌与不放回抽取都用它；揭示值与承诺不符返回 `RevealMismatch`，结果对不上返回 `ResultMismatch`。
    pub fn verify<T: Clone + PartialEq>(
        &self,
        reveal: &Reveal,
        pool: &[T],
        result: &[T],
    ) -> Result<(), DrawError> {
        if Self::of(&reveal.0 .0) != *self {
            return Err(DrawError::RevealMismatch);
        }
        match reveal.pick_without_replacement(pool, result.len()) {
            Ok(expected) if expected == result => Ok(()),
            _ => Err(DrawError::ResultMismatch),
        }
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    fn of(seed: &[u8; 32]) -> Self {
        let mut hasher = blake3::Hasher::new_derive_key(COMMIT_CONTEXT);
        hasher.update(seed);
        Self(*hasher.finalize().as_bytes())
    }
}

impl fmt::Display for Commitment {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&const_hex::encode(self.0))
    }
}

impl FromStr for Commitment {
    type Err = DrawError;

    fn from_str(text: &str) -> Result<Self, DrawError> {
        decode(text).map(Self)
    }
}

/// 揭示值：公开后任何人都能用它复算这一局的抽取，并用 [`Commitment::verify`] 核对。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reveal(Seed);

impl Reveal {
    /// 用种子确定的随机流洗牌，等价于 [`Reveal::pick_without_replacement`] 抽出全部。
    pub fn shuffle<T>(&self, items: &mut [T]) {
        shuffle_in_place(&mut SeedStream::new(&self.0 .0), items)
            .expect("the seed stream is infallible");
    }

    /// 用种子确定的随机流不放回抽 `wanted` 项；`wanted` 超过池子大小时返回 `PoolTooSmall`。
    pub fn pick_without_replacement<T: Clone>(
        &self,
        pool: &[T],
        wanted: usize,
    ) -> Result<Vec<T>, DrawError> {
        prefix(&mut SeedStream::new(&self.0 .0), pool, wanted)
    }

    /// 结束后公开的 64 位小写十六进制文本。
    pub fn to_hex(&self) -> String {
        const_hex::encode(self.0 .0)
    }

    pub fn from_hex(text: &str) -> Result<Self, DrawError> {
        decode(text).map(|bytes| Self(Seed(bytes)))
    }
}

fn decode(text: &str) -> Result<[u8; 32], DrawError> {
    const_hex::decode_to_array(text).map_err(|_| DrawError::InvalidHex)
}
