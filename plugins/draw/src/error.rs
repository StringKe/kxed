/// 抽取与见证的失败类别。
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DrawError {
    /// 操作系统随机源不可用，这次抽取没有进行。
    #[error("the operating system random source failed: {0}")]
    Entropy(String),
    /// 要抽的个数超过了池子大小。
    #[error("cannot draw {wanted} items from a pool of {pool}")]
    PoolTooSmall { pool: usize, wanted: usize },
    /// 见证值不是 64 位十六进制文本。
    #[error("a draw witness must be 64 hexadecimal characters")]
    InvalidHex,
    /// 揭示值的哈希与承诺不符：揭示值在开局后被换过，或不属于这一局。
    #[error("the reveal does not match the commitment")]
    RevealMismatch,
    /// 揭示值与承诺相符，但从池子复算出的抽取与给出的结果不同。
    #[error("the result is not the draw the reveal produces from this pool")]
    ResultMismatch,
}
