use crate::handle::*;

pub(in crate::handle) async fn system_seed_lookup(seed: String) -> Vec<SocketAddr> {
    tokio::net::lookup_host(seed)
        .await
        .map(Iterator::collect)
        .unwrap_or_default()
}

/// chitchat 只在启动时和之后每 60 秒解析 seed，启动时 seed 尚未可解析会让进程孤立一分钟。
/// 这里只在本机还看不到任何对端时补解析；集群形成后 seed 联络交给 chitchat 自己的轮次，
/// 否则 headless Service 的 seed 会让每个进程按 gossip 节奏持续向全部 Pod 发 Syn。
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
    let mut interval = tokio::time::interval(refresh_interval);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut cursor = 0usize;
    loop {
        tokio::select! {
            _ = interval.tick() => {}
            _ = handle.inner.close_notify.notified() => return,
        }
        if !handle.inner.members.load().is_empty() {
            continue;
        }
        let local = *handle.inner.gossip_addr.lock();
        for seed in &seeds {
            let mut addresses = seed_lookup(seed.clone()).await;
            addresses.retain(|address| Some(*address) != local);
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
