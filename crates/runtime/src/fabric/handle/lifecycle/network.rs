use super::tasks::{advertised_with_actual_port, register_required_task, reserve_gossip_addr};
use crate::fabric::config::{FabricConfigError, FabricDiscoveryMode, FabricSettings};
use crate::fabric::discovery::{
    DiscoveryCtx, MulticastDiscovery, PeerDiscovery, PeerSink, SeedDiscovery,
};
use crate::fabric::handle::{FabricHandle, Inner};
use crate::fabric::membership::{ChitchatMembership, MembershipTermination};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

pub(super) async fn spawn_chitchat_backend(
    config: &FabricSettings,
    handle: &FabricHandle,
) -> Result<(ChitchatMembership, MembershipTermination, SocketAddr), FabricConfigError> {
    let mut attempts = 0;
    loop {
        attempts += 1;
        let gossip_listen = reserve_gossip_addr(config.gossip_bind)?;
        let mut trial_config = config.clone();
        trial_config.gossip_advertise =
            advertised_with_actual_port(trial_config.gossip_advertise, gossip_listen);
        trial_config.gossip_bind = gossip_listen;

        match ChitchatMembership::spawn(
            &trial_config,
            gossip_listen,
            handle.is_accepting(),
            handle.task_admission_gates(),
        )
        .await
        {
            Ok((m, term)) => return Ok((m, term, gossip_listen)),
            Err(_error) if attempts < 10 && config.gossip_bind.port() == 0 => {
                tokio::time::sleep(Duration::from_millis(5 * attempts)).await;
                continue;
            }
            Err(error) => return Err(membership_spawn_error(error)),
        }
    }
}

pub(super) fn register_discoveries(
    inner: &Arc<Inner>,
    task_handle: &FabricHandle,
    config: &FabricSettings,
    bound_gossip: Option<SocketAddr>,
    seed_refresh_interval: Duration,
    seed_discovery_override: Option<Arc<dyn PeerDiscovery>>,
    extra_discoveries: Vec<Arc<dyn PeerDiscovery>>,
) -> Result<(), FabricConfigError> {
    let mut discoveries: Vec<Arc<dyn PeerDiscovery>> = Vec::new();
    if let Some(seed_override) = seed_discovery_override {
        discoveries.push(seed_override);
    } else if !config.seeds.is_empty() {
        discoveries.push(Arc::new(SeedDiscovery::new(
            config.seeds.clone(),
            seed_refresh_interval,
        )));
    }
    if config.discovery_mode == FabricDiscoveryMode::Multicast && bound_gossip.is_some() {
        let multicast = MulticastDiscovery::bind(
            config.multicast_addr,
            config.gossip_advertise,
            &inner.fabric_keys,
            &inner.cluster_id,
            seed_refresh_interval,
        )?;
        discoveries.push(Arc::new(multicast));
    }
    discoveries.extend(extra_discoveries);

    for discovery in discoveries {
        let ctx = DiscoveryCtx::for_fabric(task_handle.clone(), seed_refresh_interval);
        let sink = PeerSink::for_fabric(task_handle.clone());
        let name = discovery.name();
        register_required_task(inner, name, async move {
            discovery.run(ctx, sink).await;
        })?;
    }
    Ok(())
}

/// 配置已在 `validate_for_boot` 通过，走到这里的只有 gossip socket 的运行期 I/O 失败。
fn membership_spawn_error(error: anyhow::Error) -> FabricConfigError {
    let kind = error
        .downcast_ref::<std::io::Error>()
        .map_or(std::io::ErrorKind::Other, std::io::Error::kind);
    FabricConfigError::Io(std::io::Error::new(kind, format!("{error:#}")))
}
