use std::fmt;

/// 构造 SigV4 签名输入时的错误。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AwsSigV4Error {
    /// URL 无法解析，或不是带主机的 `http`/`https` 地址。
    Url(String),
    /// 请求头名或值不合法，或与签名器自行写入的头冲突。
    Header(String),
    /// 调用方给出的 body sha256 不是 64 位小写十六进制。
    BodyHash(String),
    /// 凭据缺失。
    Credentials(String),
}

impl fmt::Display for AwsSigV4Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Url(message) => write!(f, "invalid SigV4 request url: {message}"),
            Self::Header(message) => write!(f, "invalid SigV4 request header: {message}"),
            Self::BodyHash(message) => write!(f, "invalid SigV4 body hash: {message}"),
            Self::Credentials(message) => write!(f, "AWS credentials unavailable: {message}"),
        }
    }
}

impl std::error::Error for AwsSigV4Error {}
