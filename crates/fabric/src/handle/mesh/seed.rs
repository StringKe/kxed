use crate::handle::*;

pub(in crate::handle) async fn system_seed_lookup(seed: String) -> Vec<SocketAddr> {
    tokio::net::lookup_host(seed)
        .await
        .map(Iterator::collect)
        .unwrap_or_default()
}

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
    loop {
        tokio::select! {
            _ = interval.tick() => {}
            _ = handle.inner.close_notify.notified() => return,
        }
        for seed in &seeds {
            for address in seed_lookup(seed.clone()).await {
                if let Err(error) = membership.gossip(address).await {
                    tracing::error!(
                        %address,
                        error = %error,
                        "fabric seed gossip enqueue failed"
                    );
                    return;
                }
            }
        }
    }
}
