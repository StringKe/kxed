use std::fmt;

/// 抽取与见证的失败类别。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DrawError {
    /// 操作系统随机源不可用，这次抽取没有进行。
    Entropy(String),
    /// 要抽的个数超过了池子大小。
    PoolTooSmall { pool: usize, wanted: usize },
    /// 见证值不是 64 位十六进制文本。
    InvalidHex,
    /// 揭示值的哈希与承诺不符：揭示值在开局后被换过，或不属于这一局。
    RevealMismatch,
    /// 揭示值与承诺相符，但从池子复算出的抽取与给出的结果不同。
    ResultMismatch,
}

impl fmt::Display for DrawError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Entropy(msg) => write!(f, "the operating system random source failed: {msg}"),
            Self::PoolTooSmall { pool, wanted } => {
                write!(f, "cannot draw {wanted} items from a pool of {pool}")
            }
            Self::InvalidHex => f.write_str("a draw witness must be 64 hexadecimal characters"),
            Self::RevealMismatch => f.write_str("the reveal does not match the commitment"),
            Self::ResultMismatch => {
                f.write_str("the result is not the draw the reveal produces from this pool")
            }
        }
    }
}

impl std::error::Error for DrawError {}
