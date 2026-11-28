//! 静态字面量与 hostname DNS seeds 发现器（第 1 层 `PeerDiscovery` 实现）。

use super::{DiscoveryCtx, PeerDiscovery, PeerSink};
use async_trait::async_trait;
use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

/// 集群形成后 hostname seed 的重解析周期，沿用 chitchat 自带 DNS 刷新的 60 秒节奏。
const FORMED_SEED_REFRESH: Duration = Duration::from_secs(60);
/// 系统 resolver 挂起可达 30 秒；单次限时到点即跳过该 seed，留待下个周期继续轮询。
const SEED_LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);

type LookupFuture =
    Pin<Box<dyn Future<Output = std::io::Result<Vec<SocketAddr>>> + Send + 'static>>;
type LookupFn = Arc<dyn Fn(String) -> LookupFuture + Send + Sync>;

/// 系统 resolver 不可取消：放在独立 OS 线程上，挂起的解析不占 tokio blocking 池，runtime 退出也不等它。
pub async fn system_seed_lookup(seed: String) -> std::io::Result<Vec<SocketAddr>> {
    use std::net::ToSocketAddrs;
    let (resolved, receiver) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("kxed-fabric-seed-dns".to_string())
        .spawn(move || {
            let _ = resolved.send(seed.to_socket_addrs().map(Iterator::collect));
        })?;
    receiver
        .await
        .unwrap_or_else(|_| Err(std::io::Error::other("seed resolver thread exited")))
}

/// 静态地址与 DNS hostname seeds 发现器。
/// 孤立期按 `refresh_interval` 补解析全部 seed；集群形成后每 60 秒仅向 hostname seed 解析出的未知地址发提示，避免持续轰炸 headless Service。
pub struct SeedDiscovery {
    seeds: Vec<String>,
    refresh_interval: Duration,
    lookup: LookupFn,
}

impl SeedDiscovery {
    pub fn new(seeds: Vec<String>, refresh_interval: Duration) -> Self {
        Self::with_lookup(seeds, refresh_interval, system_seed_lookup)
    }

    pub fn with_lookup<F, Fut>(seeds: Vec<String>, refresh_interval: Duration, lookup: F) -> Self
    where
        F: Fn(String) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::io::Result<Vec<SocketAddr>>> + Send + 'static,
    {
        Self {
            seeds,
            refresh_interval,
            lookup: Arc::new(move |seed| Box::pin(lookup(seed))),
        }
    }
}

#[async_trait]
impl PeerDiscovery for SeedDiscovery {
    fn name(&self) -> &'static str {
        "seed-refresh"
    }

    async fn discover(&self, ctx: &DiscoveryCtx) -> anyhow::Result<Vec<SocketAddr>> {
        let lookup = self.lookup.clone();
        let mut resolver = SeedResolver::new(move |seed| lookup(seed));
        let mut lookups = resolver.round(&self.seeds);
        let local = ctx.local_gossip_addr();
        let mut discovered = Vec::new();
        while let Some((_, resolved)) = resolver.next(&mut lookups).await {
            if let Some(Ok(addresses)) = resolved {
                for addr in addresses {
                    if Some(addr) != local && !ctx.is_known_gossip_addr(addr) {
                        discovered.push(addr);
                    }
                }
            }
        }
        discovered.sort_unstable();
        discovered.dedup();
        Ok(discovered)
    }

    fn refresh_interval(&self, _ctx: &DiscoveryCtx) -> Option<Duration> {
        Some(self.refresh_interval)
    }

    async fn run(&self, ctx: DiscoveryCtx, sink: PeerSink) {
        let hostnames: Vec<String> = self
            .seeds
            .iter()
            .filter(|seed| seed.parse::<SocketAddr>().is_err())
            .cloned()
            .collect();
        let mut interval = tokio::time::interval(self.refresh_interval);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut cursor = 0usize;
        let mut last_round = tokio::time::Instant::now();
        let mut failing = HashSet::<String>::new();
        let lookup = self.lookup.clone();
        let mut resolver = SeedResolver::new(move |seed| lookup(seed));
        loop {
            tokio::select! {
                _ = interval.tick() => {}
                () = ctx.cancelled() => return,
            }
            #[cfg(test)]
            ctx.record_seed_refresh_tick();
            let round: &[String] = if !ctx.has_live_peers() {
                &self.seeds
            } else if !hostnames.is_empty() && last_round.elapsed() >= FORMED_SEED_REFRESH {
                &hostnames
            } else {
                continue;
            };
            last_round = tokio::time::Instant::now();
            let local = ctx.local_gossip_addr();
            // 并发解析：一个 seed 的 resolver 挂起不能拖住其余 seed 的提示。
            let mut lookups = resolver.round(round);
            while let Some((seed, resolved)) = resolver.next(&mut lookups).await {
                let mut addresses = match resolved {
                    Some(Ok(addresses)) if !addresses.is_empty() => {
                        if failing.remove(&seed) {
                            tracing::info!(%seed, "fabric seed resolved again");
                        }
                        addresses
                    }
                    failure => {
                        record_seed_failure(&ctx, &mut failing, &seed, failure);
                        continue;
                    }
                };
                addresses.retain(|address| {
                    Some(*address) != local && !ctx.is_known_gossip_addr(*address)
                });
                addresses.sort_unstable();
                addresses.dedup();
                let Some(address) = addresses.get(cursor % addresses.len().max(1)).copied() else {
                    continue;
                };
                sink.report([address]).await;
            }
            cursor = cursor.wrapping_add(1);
        }
    }
}

/// 单个 seed 的解析结果；`None` 表示限时内尚未返回，future 保留在 `pending` 中供后续周期继续轮询。
type Resolved = Option<std::io::Result<Vec<SocketAddr>>>;
type Pending<F> = Pin<Box<F>>;
type RoundLookup<F> = Pin<
    Box<dyn Future<Output = (String, Result<std::io::Result<Vec<SocketAddr>>, Pending<F>>)> + Send>,
>;
pub(crate) type Round<F> = FuturesUnordered<RoundLookup<F>>;

/// 系统 resolver 不可取消，丢弃 future 不会终止底层线程；每个 seed 至多维持一个在途解析，未完成的 future 留在 `pending` 中跨周期复用。
pub(crate) struct SeedResolver<Lookup, F> {
    lookup: Lookup,
    pending: HashMap<String, Pending<F>>,
}

impl<Lookup, F> SeedResolver<Lookup, F>
where
    Lookup: Fn(String) -> F,
    F: Future<Output = std::io::Result<Vec<SocketAddr>>> + Send + 'static,
{
    pub(crate) fn new(lookup: Lookup) -> Self {
        Self {
            lookup,
            pending: HashMap::new(),
        }
    }

    pub(crate) fn round(&mut self, seeds: &[String]) -> Round<F> {
        seeds
            .iter()
            .map(|seed| {
                let mut lookup = self
                    .pending
                    .remove(seed)
                    .unwrap_or_else(|| Box::pin((self.lookup)(seed.clone())));
                let seed = seed.clone();
                Box::pin(async move {
                    match tokio::time::timeout(SEED_LOOKUP_TIMEOUT, &mut lookup).await {
                        Ok(resolved) => (seed, Ok(resolved)),
                        Err(_) => (seed, Err(lookup)),
                    }
                }) as RoundLookup<F>
            })
            .collect()
    }

    pub(crate) async fn next(&mut self, round: &mut Round<F>) -> Option<(String, Resolved)> {
        let (seed, outcome) = round.next().await?;
        match outcome {
            Ok(resolved) => Some((seed, Some(resolved))),
            Err(lookup) => {
                self.pending.insert(seed.clone(), lookup);
                Some((seed, None))
            }
        }
    }
}

/// 每次失败都计数，warn 只在 seed 从可解析转为失败时写一次，孤立期按 gossip 间隔重试不会刷屏。
fn record_seed_failure(
    ctx: &DiscoveryCtx,
    failing: &mut HashSet<String>,
    seed: &str,
    failure: Resolved,
) {
    ctx.record_seed_resolve_failure();
    if !failing.insert(seed.to_string()) {
        return;
    }
    let reason = match failure {
        Some(Ok(_)) => "resolved to no address".to_string(),
        Some(Err(error)) => error.to_string(),
        None => format!("timed out after {SEED_LOOKUP_TIMEOUT:?}"),
    };
    tracing::warn!(%seed, %reason, "fabric seed resolution failed");
}
