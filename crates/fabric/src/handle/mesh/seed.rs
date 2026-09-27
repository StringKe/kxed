use crate::handle::*;

/// 集群形成后 hostname seed 的重解析周期，沿用 chitchat 自带 DNS 刷新的 60 秒节奏。
const FORMED_SEED_REFRESH: Duration = Duration::from_secs(60);

pub(in crate::handle) async fn system_seed_lookup(seed: String) -> Vec<SocketAddr> {
    tokio::net::lookup_host(seed)
        .await
        .map(Iterator::collect)
        .unwrap_or_default()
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
    LookupFuture: Future<Output = Vec<SocketAddr>> + Send + 'static,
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
        for seed in round {
            let mut addresses = seed_lookup(seed.clone()).await;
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
