use crate::handle::FabricHandle;
use crate::membership::Membership;
use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

/// 集群形成后 hostname seed 的重解析周期，沿用 chitchat 自带 DNS 刷新的 60 秒节奏。
const FORMED_SEED_REFRESH: Duration = Duration::from_secs(60);
/// 系统 resolver 挂起可达 30 秒；限时后本轮放弃这个 seed，下一轮再试。
const SEED_LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);

/// 系统 resolver 不可取消：放在独立 OS 线程上，挂起的解析不占 tokio blocking 池，runtime 退出也不等它。
pub(in crate::handle) async fn system_seed_lookup(
    seed: String,
) -> std::io::Result<Vec<SocketAddr>> {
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

/// hostname seed 只由这条受 shutdown 管理的循环解析：交给 chitchat 会让 boot 在绑定 UDP 前等一次系统 DNS，
/// 并留下 shutdown 管不到的 detached 刷新 task。孤立期按 gossip 间隔补解析全部 seed；集群形成后
/// 每 60 秒只向 hostname seed 解析出的未知地址发 Syn，用来合并分区，同时不让 headless Service 被持续轰炸。
pub(in crate::handle) async fn seed_refresh_loop<Lookup, LookupFuture>(
    handle: FabricHandle,
    membership: Arc<Membership>,
    seeds: Vec<String>,
    refresh_interval: Duration,
    seed_lookup: Lookup,
) where
    Lookup: Fn(String) -> LookupFuture + Send + Sync + 'static,
    LookupFuture: Future<Output = std::io::Result<Vec<SocketAddr>>> + Send + 'static,
{
    let hostnames: Vec<String> = seeds
        .iter()
        .filter(|seed| seed.parse::<SocketAddr>().is_err())
        .cloned()
        .collect();
    let mut interval = tokio::time::interval(refresh_interval);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut cursor = 0usize;
    let mut last_round = tokio::time::Instant::now();
    let mut failing = HashSet::<String>::new();
    let mut resolver = SeedResolver::new(seed_lookup);
    loop {
        tokio::select! {
            _ = interval.tick() => {}
            _ = handle.inner.close_notify.notified() => return,
        }
        #[cfg(test)]
        handle
            .inner
            .seed_refresh_ticks
            .fetch_add(1, Ordering::SeqCst);
        let members = handle.inner.members.load_full();
        let round: &[String] = if members.is_empty() {
            &seeds
        } else if !hostnames.is_empty() && last_round.elapsed() >= FORMED_SEED_REFRESH {
            &hostnames
        } else {
            continue;
        };
        last_round = tokio::time::Instant::now();
        let local = *handle.inner.gossip_addr.lock();
        // 并发解析：一个 seed 的 resolver 挂起不能拖住其余 seed 的 Syn。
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
                    record_seed_failure(&handle, &mut failing, &seed, failure);
                    continue;
                }
            };
            addresses.retain(|address| {
                Some(*address) != local
                    && !members.values().any(|peer| peer.gossip_addr == *address)
            });
            addresses.sort_unstable();
            addresses.dedup();
            let Some(address) = addresses.get(cursor % addresses.len().max(1)).copied() else {
                continue;
            };
            if let Err(error) = membership.gossip(address).await {
                tracing::error!(
                    %address,
                    error = %error,
                    "fabric seed gossip enqueue failed"
                );
                return;
            }
        }
        cursor = cursor.wrapping_add(1);
    }
}

/// 一个 seed 的解析结果；`None` 表示本轮限时内没有返回，future 留待下一轮继续 poll。
type Resolved = Option<std::io::Result<Vec<SocketAddr>>>;
type Pending<LookupFuture> = Pin<Box<LookupFuture>>;
type RoundLookup<LookupFuture> = Pin<
    Box<
        dyn Future<
                Output = (
                    String,
                    Result<std::io::Result<Vec<SocketAddr>>, Pending<LookupFuture>>,
                ),
            > + Send,
    >,
>;
pub(in crate::handle) type Round<LookupFuture> = FuturesUnordered<RoundLookup<LookupFuture>>;

/// 系统 resolver 不可取消，超时丢弃 future 不会停掉它的线程；每个 seed 至多一个在途解析，
/// 上一轮超时的 future 留在 `pending`，下一轮接着 poll 而不是再起一个线程。
pub(in crate::handle) struct SeedResolver<Lookup, LookupFuture> {
    lookup: Lookup,
    pending: HashMap<String, Pending<LookupFuture>>,
}

impl<Lookup, LookupFuture> SeedResolver<Lookup, LookupFuture>
where
    Lookup: Fn(String) -> LookupFuture,
    LookupFuture: Future<Output = std::io::Result<Vec<SocketAddr>>> + Send + 'static,
{
    pub(in crate::handle) fn new(lookup: Lookup) -> Self {
        Self {
            lookup,
            pending: HashMap::new(),
        }
    }

    pub(in crate::handle) fn round(&mut self, seeds: &[String]) -> Round<LookupFuture> {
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
                }) as RoundLookup<LookupFuture>
            })
            .collect()
    }

    pub(in crate::handle) async fn next(
        &mut self,
        round: &mut Round<LookupFuture>,
    ) -> Option<(String, Resolved)> {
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
    handle: &FabricHandle,
    failing: &mut HashSet<String>,
    seed: &str,
    failure: Resolved,
) {
    handle
        .inner
        .metrics
        .seed_resolve_failures
        .fetch_add(1, Ordering::Relaxed);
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
