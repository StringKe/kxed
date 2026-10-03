use crate::handle::FabricHandle;
use crate::membership::Membership;
use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use std::collections::HashSet;
use std::future::Future;
use std::net::SocketAddr;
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
    loop {
        tokio::select! {
            _ = interval.tick() => {}
            _ = handle.inner.close_notify.notified() => return,
        }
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
        let mut lookups: FuturesUnordered<_> = round
            .iter()
            .map(|seed| {
                let lookup = tokio::time::timeout(SEED_LOOKUP_TIMEOUT, seed_lookup(seed.clone()));
                async move { (seed, lookup.await) }
            })
            .collect();
        while let Some((seed, resolved)) = lookups.next().await {
            let mut addresses = match resolved {
                Ok(Ok(addresses)) if !addresses.is_empty() => {
                    if failing.remove(seed) {
                        tracing::info!(%seed, "fabric seed resolved again");
                    }
                    addresses
                }
                failure => {
                    record_seed_failure(&handle, &mut failing, seed, failure);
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

/// 每次失败都计数，warn 只在 seed 从可解析转为失败时写一次，孤立期按 gossip 间隔重试不会刷屏。
fn record_seed_failure(
    handle: &FabricHandle,
    failing: &mut HashSet<String>,
    seed: &str,
    failure: Result<std::io::Result<Vec<SocketAddr>>, tokio::time::error::Elapsed>,
) {
    handle
        .inner
        .metrics
        .seed_resolve_failed
        .fetch_add(1, Ordering::Relaxed);
    if !failing.insert(seed.to_string()) {
        return;
    }
    let reason = match failure {
        Ok(Ok(_)) => "resolved to no address".to_string(),
        Ok(Err(error)) => error.to_string(),
        Err(_) => format!("timed out after {SEED_LOOKUP_TIMEOUT:?}"),
    };
    tracing::warn!(%seed, %reason, "fabric seed resolution failed");
}
