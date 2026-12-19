//! DNS 记录写入：三家服务商的建改删、owner 标记、冲突、幂等与签名，全部对本地 mock 服务验证。

mod alidns;
mod cloudflare;
mod route53;
mod support;
