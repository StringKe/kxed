pub use kxed_plugins::dns::{
    acs3_sign, Acs3Request, Acs3Signature, AliDnsConfig, CloudflareConfig, DnsAlias,
    DnsConflictPolicy, DnsDeleteOutcome, DnsError, DnsOwner, DnsRecordClient, DnsRecordData,
    DnsRecordKey, DnsRecordSpec, DnsRecordType, DnsTtl, DnsWriteOutcome, Route53Config,
};
#[cfg(feature = "dns-verify")]
pub use kxed_plugins::dns::{
    DnsHop, DnsHopResult, DnsVerdict, DnsVerifier, DnsVerifyOptions, DnsVerifyReport,
    DnsVerifyTarget,
};
