//! 通用 AWS Signature Version 4 签名器：对任意 AWS 服务计算 `Authorization`、`X-Amz-Date`、`X-Amz-Content-Sha256` 与 `X-Amz-Security-Token`，并可直接签 `reqwest` 请求。
//! 签名器只负责签名：不序列化请求体、不解析响应、不重试，也不处理分页与 `ETag`。
//! 用法与调用 CloudFront 的示例见仓库手册 `crates/plugins/docs/DNS.md`。

mod credentials;
mod error;
mod request;
mod sign;
#[cfg(feature = "aws-sigv4a")]
mod v4a;

pub use credentials::AwsCredentials;
pub use error::AwsSigV4Error;
pub use request::AwsSigner;
pub use sign::{
    sign, AwsSigV4Body, AwsSigV4Headers, AwsSigV4Options, AwsSigV4Request, AwsSigV4Scope,
};
#[cfg(feature = "aws-sigv4a")]
pub use v4a::AwsSigV4aSigner;
