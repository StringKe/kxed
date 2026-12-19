//! DNS 记录写入：在 Cloudflare、Route53、阿里云 DNS 上建、改、删 A、AAAA、CNAME、TXT 记录（Route53 另支持别名记录），只改动带调用方 owner 标记的记录。
//!
//! 另见 `dns-verify` feature 的 [`DnsVerifier`]，用来核验对方 DNS 是否已指向期望目标。

mod alidns;
mod client;
mod cloudflare;
mod error;
mod record;
mod route53;
#[cfg(feature = "dns-verify")]
mod verify;

pub use alidns::acs3::{acs3_sign, Acs3Request, Acs3Signature};
pub use alidns::AliDnsConfig;
pub use client::DnsRecordClient;
pub use cloudflare::CloudflareConfig;
pub use error::DnsError;
pub use record::{
    DnsAlias, DnsConflictPolicy, DnsDeleteOutcome, DnsOwner, DnsRecordData, DnsRecordKey,
    DnsRecordSpec, DnsRecordType, DnsTtl, DnsWriteOutcome,
};
pub use route53::Route53Config;
#[cfg(feature = "dns-verify")]
pub use verify::{
    DnsHop, DnsHopResult, DnsVerdict, DnsVerifier, DnsVerifyOptions, DnsVerifyReport,
    DnsVerifyTarget,
};
