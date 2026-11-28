use parking_lot::Mutex;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hash};
use std::net::IpAddr;
use std::sync::Arc;

const SHARDS: usize = 64;

/// IPv4 按单个地址计数；IPv6 按 /64 计数，一台主机通常独占一个 /64，按完整地址计会被随机后缀绕过。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SourceKey {
    V4(u32),
    V6(u64),
}

impl SourceKey {
    pub(crate) fn of(ip: IpAddr) -> Self {
        match ip.to_canonical() {
            IpAddr::V4(ip) => Self::V4(u32::from(ip)),
            IpAddr::V6(ip) => Self::V6((u128::from(ip) >> 64) as u64),
        }
    }
}

/// WebSocket、业务 TCP、SSE 与流式 gRPC 共用的按来源连接配额。豁免网段（默认 loopback、反向代理网段）不计数。
pub(crate) struct SourceQuota {
    inner: Arc<QuotaInner>,
}

struct QuotaInner {
    max_per_source: u32,
    exempt: Vec<ipnet::IpNet>,
    hasher: std::collections::hash_map::RandomState,
    shards: [Mutex<HashMap<SourceKey, u32>>; SHARDS],
}

/// 持有期间占用来源的一个名额，drop 时归还；计数归零时删除 entry，表大小只随当前在线来源增长。
pub(crate) struct SourcePermit {
    inner: Arc<QuotaInner>,
    key: SourceKey,
}

impl SourceQuota {
    pub(crate) fn new(max_per_source: usize, exempt: Vec<ipnet::IpNet>) -> Self {
        Self {
            inner: Arc::new(QuotaInner {
                max_per_source: u32::try_from(max_per_source).unwrap_or(u32::MAX),
                exempt,
                hasher: std::collections::hash_map::RandomState::new(),
                shards: std::array::from_fn(|_| Mutex::new(HashMap::new())),
            }),
        }
    }

    /// `Ok(None)` 表示来源豁免；`Err(())` 表示该来源的名额已满。
    pub(crate) fn try_acquire(&self, ip: IpAddr) -> Result<Option<SourcePermit>, ()> {
        let canonical = ip.to_canonical();
        if self.inner.exempt.iter().any(|net| net.contains(&canonical)) {
            return Ok(None);
        }
        let key = SourceKey::of(canonical);
        let mut shard = self.inner.shard(key).lock();
        let count = shard.entry(key).or_insert(0);
        if *count >= self.inner.max_per_source {
            return Err(());
        }
        *count += 1;
        Ok(Some(SourcePermit {
            inner: self.inner.clone(),
            key,
        }))
    }

    #[cfg(test)]
    pub(crate) fn tracked(&self, ip: IpAddr) -> Option<u32> {
        let key = SourceKey::of(ip);
        self.inner.shard(key).lock().get(&key).copied()
    }
}

impl QuotaInner {
    fn shard(&self, key: SourceKey) -> &Mutex<HashMap<SourceKey, u32>> {
        &self.shards[(self.hasher.hash_one(key) as usize) % SHARDS]
    }
}

impl Drop for SourcePermit {
    fn drop(&mut self) {
        let mut shard = self.inner.shard(self.key).lock();
        if let Some(count) = shard.get_mut(&self.key) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                shard.remove(&self.key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn ipv6_addresses_in_the_same_64_share_one_count() {
        let quota = SourceQuota::new(2, Vec::new());
        let first = quota.try_acquire(ip("2001:db8:1:2::1")).unwrap();
        let second = quota.try_acquire(ip("2001:db8:1:2:ffff::9")).unwrap();
        assert!(first.is_some() && second.is_some());
        assert!(quota.try_acquire(ip("2001:db8:1:2::3")).is_err());
        assert!(quota.try_acquire(ip("2001:db8:1:3::1")).unwrap().is_some());
    }

    #[test]
    fn ipv4_mapped_ipv6_counts_as_the_ipv4_source() {
        let quota = SourceQuota::new(1, Vec::new());
        let _held = quota.try_acquire(ip("192.0.2.7")).unwrap();
        assert!(quota.try_acquire(ip("::ffff:192.0.2.7")).is_err());
    }

    #[test]
    fn a_dropped_permit_returns_its_slot_and_removes_the_entry() {
        let quota = SourceQuota::new(1, Vec::new());
        let held = quota.try_acquire(ip("192.0.2.8")).unwrap();
        assert_eq!(quota.tracked(ip("192.0.2.8")), Some(1));
        drop(held);
        assert_eq!(quota.tracked(ip("192.0.2.8")), None);
        assert!(quota.try_acquire(ip("192.0.2.8")).unwrap().is_some());
    }

    /// SSE 与流式 gRPC 经 `try_admit_connection` 占来源配额与全局名额：一个来源占满份额后，其他来源照常接纳。
    #[tokio::test]
    async fn long_responses_draw_on_the_source_quota_and_the_connection_limit() {
        use crate::runtime::{ConnectionProtocol, ConnectionReject, TransportLimits};
        let mut config =
            kxed_runtime::fabric::FabricSettings::with_ephemeral_ports().expect("config");
        config.capabilities = kxed_runtime::fabric::ProcessCapabilities::PUBLIC_CONNECTIONS;
        let transport = TransportLimits {
            connections_max: 3,
            connections_per_source: 2,
            exempt_sources: Vec::new(),
            ..TransportLimits::default()
        };
        let runtime = super::super::boot_runtime_with(config, transport, None)
            .await
            .expect("runtime");
        runtime
            .ready
            .store(true, std::sync::atomic::Ordering::Release);
        let flooding = ip("192.0.2.1");
        let held = [ConnectionProtocol::Sse, ConnectionProtocol::GrpcStream].map(|protocol| {
            runtime
                .try_admit_connection(protocol, Some(flooding))
                .expect("within the source quota")
        });
        for protocol in [ConnectionProtocol::Sse, ConnectionProtocol::WebSocket] {
            assert_eq!(
                runtime.try_admit_connection(protocol, Some(flooding)).err(),
                Some(ConnectionReject::SourceBusy)
            );
        }
        let other = runtime
            .try_admit_connection(ConnectionProtocol::Sse, Some(ip("2001:db8::1")))
            .expect("another source keeps its share");
        assert_eq!(
            runtime
                .try_admit_connection(ConnectionProtocol::GrpcStream, Some(ip("198.51.100.1")))
                .err(),
            Some(ConnectionReject::Busy)
        );

        let metrics = runtime.render_metrics();
        for series in [
            "kxed_connection_admission_reject_total{protocol=\"sse\",reason=\"source_busy\"} 1",
            "kxed_connection_admission_reject_total{protocol=\"grpc_stream\",reason=\"busy\"} 1",
        ] {
            assert!(metrics.lines().any(|line| line == series), "{series}");
        }
        drop((held, other));
        runtime.shutdown().await.expect("shutdown");
    }

    #[test]
    fn exempt_networks_are_not_counted() {
        let quota = SourceQuota::new(1, vec!["10.0.0.0/8".parse().unwrap()]);
        let held = (0..4)
            .map(|_| quota.try_acquire(ip("10.1.2.3")).unwrap())
            .collect::<Vec<_>>();
        assert!(held.iter().all(Option::is_none));
        assert_eq!(quota.tracked(ip("10.1.2.3")), None);
    }
}
