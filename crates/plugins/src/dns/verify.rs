use super::DnsError;
use hickory_resolver::Resolver;
use hickory_resolver::config::{NameServerConfig, ResolverConfig, ResolverOpts};
use hickory_resolver::net::NetError;
use hickory_resolver::net::runtime::TokioRuntimeProvider;
use hickory_resolver::proto::rr::{Name, RData, RecordType};
use std::collections::BTreeSet;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

const DEFAULT_MAX_HOPS: usize = 8;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(3);
const DEFAULT_ATTEMPTS: usize = 2;

/// 核验选项。上游 DNS 服务器必须显式给出或沿用默认公共解析器，核验不读取系统 resolver 配置，也不缓存结果。
#[derive(Clone, Debug)]
pub struct DnsVerifyOptions {
    pub upstreams: Vec<SocketAddr>,
    pub max_hops: usize,
    pub timeout: Duration,
    pub attempts: usize,
}

impl Default for DnsVerifyOptions {
    fn default() -> Self {
        Self {
            upstreams: vec![
                SocketAddr::from(([1, 1, 1, 1], 53)),
                SocketAddr::from(([8, 8, 8, 8], 53)),
            ],
            max_hops: DEFAULT_MAX_HOPS,
            timeout: DEFAULT_TIMEOUT,
            attempts: DEFAULT_ATTEMPTS,
        }
    }
}

impl DnsVerifyOptions {
    pub fn with_upstreams(mut self, upstreams: Vec<SocketAddr>) -> Self {
        self.upstreams = upstreams;
        self
    }

    pub fn with_max_hops(mut self, max_hops: usize) -> Self {
        self.max_hops = max_hops;
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_attempts(mut self, attempts: usize) -> Self {
        self.attempts = attempts;
        self
    }
}

/// 期望目标。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DnsVerifyTarget {
    /// 链路上某一跳的 CNAME 目标等于该名字即通过。
    Cname(String),
    /// 链路末端解析出的 A、AAAA 地址非空且全部落在该集合内才通过。
    Addresses(Vec<IpAddr>),
}

/// 一跳的解析结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DnsHopResult {
    Cname(String),
    Addresses(Vec<IpAddr>),
    NoRecords,
    NxDomain,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DnsHop {
    pub name: String,
    pub result: DnsHopResult,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DnsVerdict {
    Matched,
    /// 链路走完但没有指向期望目标。
    Mismatch,
    /// CNAME 链成环。
    Loop,
    /// 超过 `max_hops` 仍未走完。
    TooManyHops,
    NxDomain,
    /// 链路末端没有任何 A、AAAA 记录。
    NoRecords,
    /// 上游无响应或返回错误，结论不可判定。
    ResolverFailed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DnsVerifyReport {
    pub hostname: String,
    pub hops: Vec<DnsHop>,
    pub addresses: Vec<IpAddr>,
    pub verdict: DnsVerdict,
}

impl DnsVerifyReport {
    pub fn is_match(&self) -> bool {
        self.verdict == DnsVerdict::Matched
    }
}

/// 按 CNAME 链逐跳解析并核验主机名是否指向期望目标。
pub struct DnsVerifier {
    resolver: Resolver<TokioRuntimeProvider>,
    max_hops: usize,
}

impl DnsVerifier {
    pub fn new(options: DnsVerifyOptions) -> Result<Self, DnsError> {
        if options.upstreams.is_empty() {
            return Err(DnsError::Invalid(
                "at least one upstream DNS server is required".into(),
            ));
        }
        if options.max_hops == 0 {
            return Err(DnsError::Invalid("max_hops must be positive".into()));
        }
        let servers = options
            .upstreams
            .iter()
            .map(|addr| {
                let mut server = NameServerConfig::udp_and_tcp(addr.ip());
                for connection in &mut server.connections {
                    connection.port = addr.port();
                }
                server
            })
            .collect();
        let mut opts = ResolverOpts::default();
        opts.cache_size = 0;
        opts.timeout = options.timeout;
        opts.attempts = options.attempts;
        opts.use_hosts_file = hickory_resolver::config::ResolveHosts::Never;
        let resolver = Resolver::builder_with_config(
            ResolverConfig::from_name_servers(servers),
            TokioRuntimeProvider::default(),
        )
        .with_options(opts)
        .build()
        .map_err(|e| DnsError::Failed(format!("DNS resolver init failed: {e}")))?;
        Ok(Self {
            resolver,
            max_hops: options.max_hops,
        })
    }

    pub async fn verify(
        &self,
        hostname: &str,
        target: &DnsVerifyTarget,
    ) -> Result<DnsVerifyReport, DnsError> {
        let hostname = super::record::validate_name(hostname)?;
        let wanted_cname = match target {
            DnsVerifyTarget::Cname(name) => Some(super::record::validate_name(name)?),
            DnsVerifyTarget::Addresses(addresses) if addresses.is_empty() => {
                return Err(DnsError::Invalid("expected address set is empty".into()));
            }
            DnsVerifyTarget::Addresses(_) => None,
        };
        let mut report = DnsVerifyReport {
            hostname: hostname.clone(),
            hops: Vec::new(),
            addresses: Vec::new(),
            verdict: DnsVerdict::Mismatch,
        };
        let mut visited = BTreeSet::from([hostname.clone()]);
        let mut current = hostname;
        loop {
            match self.lookup_cname(&current).await {
                Lookup::Found(next) => {
                    report.hops.push(DnsHop {
                        name: current.clone(),
                        result: DnsHopResult::Cname(next.clone()),
                    });
                    if wanted_cname.as_deref() == Some(next.as_str()) {
                        report.verdict = DnsVerdict::Matched;
                        return Ok(report);
                    }
                    if !visited.insert(next.clone()) {
                        report.verdict = DnsVerdict::Loop;
                        return Ok(report);
                    }
                    if report.hops.len() >= self.max_hops {
                        report.verdict = DnsVerdict::TooManyHops;
                        return Ok(report);
                    }
                    current = next;
                }
                Lookup::Empty => break,
                Lookup::NxDomain => {
                    report.hops.push(DnsHop {
                        name: current,
                        result: DnsHopResult::NxDomain,
                    });
                    report.verdict = DnsVerdict::NxDomain;
                    return Ok(report);
                }
                Lookup::Failed(message) => {
                    report.verdict = DnsVerdict::ResolverFailed(message);
                    return Ok(report);
                }
            }
        }
        let addresses = match self.lookup_addresses(&current).await {
            Ok(addresses) => addresses,
            Err(message) => {
                report.verdict = DnsVerdict::ResolverFailed(message);
                return Ok(report);
            }
        };
        report.hops.push(DnsHop {
            name: current,
            result: if addresses.is_empty() {
                DnsHopResult::NoRecords
            } else {
                DnsHopResult::Addresses(addresses.clone())
            },
        });
        report.verdict = match target {
            DnsVerifyTarget::Cname(_) => DnsVerdict::Mismatch,
            DnsVerifyTarget::Addresses(_) if addresses.is_empty() => DnsVerdict::NoRecords,
            DnsVerifyTarget::Addresses(expected) => {
                if addresses.iter().all(|a| expected.contains(a)) {
                    DnsVerdict::Matched
                } else {
                    DnsVerdict::Mismatch
                }
            }
        };
        report.addresses = addresses;
        Ok(report)
    }

    async fn lookup_cname(&self, name: &str) -> Lookup {
        match self.resolver.lookup(fqdn(name), RecordType::CNAME).await {
            Ok(lookup) => lookup
                .answers()
                .iter()
                .find_map(|record| match &record.data {
                    RData::CNAME(cname) => Some(normalize(&cname.0)),
                    _ => None,
                })
                .map_or(Lookup::Empty, Lookup::Found),
            Err(error) => classify(&error),
        }
    }

    async fn lookup_addresses(&self, name: &str) -> Result<Vec<IpAddr>, String> {
        let mut found = BTreeSet::new();
        for record_type in [RecordType::A, RecordType::AAAA] {
            match self.resolver.lookup(fqdn(name), record_type).await {
                Ok(lookup) => {
                    for record in lookup.answers() {
                        match &record.data {
                            RData::A(a) => {
                                found.insert(IpAddr::from(a.0));
                            }
                            RData::AAAA(aaaa) => {
                                found.insert(IpAddr::from(aaaa.0));
                            }
                            _ => {}
                        }
                    }
                }
                Err(error) => match classify(&error) {
                    Lookup::Empty | Lookup::NxDomain => {}
                    Lookup::Failed(message) => return Err(message),
                    Lookup::Found(_) => {}
                },
            }
        }
        Ok(found.into_iter().collect())
    }
}

enum Lookup {
    Found(String),
    Empty,
    NxDomain,
    Failed(String),
}

fn classify(error: &NetError) -> Lookup {
    if error.is_nx_domain() {
        Lookup::NxDomain
    } else if error.is_no_records_found() {
        Lookup::Empty
    } else {
        Lookup::Failed(error.to_string())
    }
}

fn fqdn(name: &str) -> String {
    format!("{name}.")
}

fn normalize(name: &Name) -> String {
    name.to_ascii().trim_end_matches('.').to_ascii_lowercase()
}
