mod endpoint;
mod failover;

use crate::mesh::config::{
    MeshConfig, MeshDialMode, MeshE2eMode, MeshPeerConfig, MAX_PEER_TOTAL_CONNECTIONS,
};
use crate::mesh::error::MeshError;
use crate::mesh::handlers::MeshHandlers;
use crate::mesh::registry::MeshRegistry;
use crate::mesh::session::SessionContext;
use crate::mesh::transport::build_tls_client_config;
use endpoint::{
    drive_dns_reconciler, drive_single_endpoint_dialer, parse_url_endpoint, ParsedEndpoint,
};
use failover::drive_failover_dialer;
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};
use kxed_core::AppCtx;
use rustls::ClientConfig;
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

pub(super) const MAX_RECONNECT_BACKOFF: Duration = Duration::from_secs(30);
pub(super) const MIN_HEALTHY_SESSION: Duration = Duration::from_secs(1);
const DUPLICATE_DIRECTION_POLL_INTERVAL: Duration = Duration::from_secs(30);

/// Equal Jitter 退避：`[backoff / 2, backoff]` 均匀随机抖动，防止断线重连风暴。
pub(crate) fn jittered_backoff(backoff: Duration) -> Duration {
    let mut raw = [0u8; 8];
    let unit = if getrandom::fill(&mut raw).is_ok() {
        (u64::from_le_bytes(raw) as f64) / (u64::MAX as f64)
    } else {
        1.0
    };
    kxed_utils::retry::BackoffPolicy::new(backoff, backoff)
        .with_jitter(kxed_utils::retry::JitterMode::Equal)
        .delay_for_attempt(0, unit)
}

#[derive(Clone)]
pub(super) struct DialerShared {
    pub(super) peer_name: String,
    pub(super) local_slug: String,
    pub(super) local_instance_id: String,
    pub(super) local_boot_id: [u8; 16],
    pub(super) effective_e2e_mode: MeshE2eMode,
    pub(super) config: Arc<MeshConfig>,
    pub(super) tls_config: Option<Arc<ClientConfig>>,
    pub(super) handlers: Arc<MeshHandlers>,
    pub(super) registry: Arc<MeshRegistry>,
    pub(super) app_ctx: AppCtx,
}

impl DialerShared {
    pub(super) fn session_ctx(
        &self,
        dial_slot: u32,
        conn_epoch: u64,
        peer_drain_notify: Option<Arc<Notify>>,
        stop: CancellationToken,
    ) -> SessionContext {
        SessionContext {
            local_slug: self.local_slug.clone(),
            local_instance_id: self.local_instance_id.clone(),
            local_boot_id: self.local_boot_id,
            dial_slot: Some(dial_slot),
            conn_epoch,
            expected_peer_slug: Some(self.peer_name.clone()),
            effective_e2e_mode: self.effective_e2e_mode,
            peer_drain_notify,
            config: Arc::clone(&self.config),
            handlers: Arc::clone(&self.handlers),
            registry: Arc::clone(&self.registry),
            app_ctx: self.app_ctx.clone(),
            stop,
        }
    }
}

pub(super) fn is_non_resetting_error(err: &MeshError) -> bool {
    matches!(
        err,
        MeshError::AuthFailed { .. }
            | MeshError::PeerNotAllowed { .. }
            | MeshError::Protocol { .. }
            | MeshError::InstanceIdConflict { .. }
    )
}

/// 处理双向互拨让步：对端这个实例的入站会话还健康时一直等，不重拨；注销事件唤醒，另每 30 秒查一次是否开始排水。
/// 返回 `true` 表示等过且那条入站会话已不可用，调用方重置退避并立刻重拨；一开始就没有健康入站会话时返回 `false`，避免死锁。
pub(crate) async fn wait_duplicate_direction(
    registry: &MeshRegistry,
    peer_name: &str,
    instance_id: &str,
    stop: &CancellationToken,
) -> bool {
    let notify = registry.inbound_unregistered_notify();
    let mut waited = false;
    loop {
        let notified = notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if !registry.has_healthy_inbound(peer_name, instance_id) {
            return waited;
        }
        waited = true;
        tokio::select! {
            () = stop.cancelled() => return true,
            () = &mut notified => {}
            () = tokio::time::sleep(DUPLICATE_DIRECTION_POLL_INTERVAL) => {}
        }
    }
}

pub(super) async fn sleep_backoff(backoff: Duration, stop: &CancellationToken) -> bool {
    let sleep_for = jittered_backoff(backoff);
    tokio::select! {
        () = stop.cancelled() => true,
        () = tokio::time::sleep(sleep_for) => false,
    }
}

/// 按 `peers.<slug>.dial_mode` 与 `connections` 并发拉起全部出站拨号与 DNS 对账任务。
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_peer_dialers(
    ctx: &PluginRun,
    config: &Arc<MeshConfig>,
    local_slug: &str,
    local_instance_id: &str,
    local_boot_id: [u8; 16],
    next_dial_slot: Arc<AtomicU32>,
    handlers: &Arc<MeshHandlers>,
    registry: &Arc<MeshRegistry>,
    app_ctx: &AppCtx,
    stop: &CancellationToken,
) -> PluginResult {
    let needs_tls = config
        .peers
        .values()
        .any(|p| p.urls.iter().any(|u| u.starts_with("wss://")));
    let tls_config = if needs_tls || config.tls_ca_pem.is_some() {
        Some(
            build_tls_client_config(config.tls_ca_pem.as_deref())
                .map_err(|err| PluginError::config(err.to_string()))?,
        )
    } else {
        None
    };

    for (peer_name, peer_cfg) in &config.peers {
        if peer_cfg.urls.is_empty() {
            continue;
        }
        let shared = DialerShared {
            peer_name: peer_name.clone(),
            local_slug: local_slug.to_owned(),
            local_instance_id: local_instance_id.to_owned(),
            local_boot_id,
            effective_e2e_mode: config.effective_e2e_mode(Some(peer_cfg)),
            config: Arc::clone(config),
            tls_config: tls_config.clone(),
            handlers: Arc::clone(handlers),
            registry: Arc::clone(registry),
            app_ctx: app_ctx.clone(),
        };
        let conn_count = peer_cfg.connections.max(1);
        match peer_cfg.dial_mode {
            MeshDialMode::Failover => {
                for conn_idx in 0..conn_count {
                    let dial_slot = next_dial_slot.fetch_add(1, Ordering::Relaxed);
                    let task_name = format!("mesh-dialer-{peer_name}-{conn_idx}");
                    let urls = peer_cfg.urls.clone();
                    let lane_shared = shared.clone();
                    let lane_stop = stop.clone();
                    ctx.spawn(&task_name, async move {
                        drive_failover_dialer(conn_idx, dial_slot, urls, lane_shared, lane_stop)
                            .await;
                        Ok(())
                    })?;
                }
            }
            MeshDialMode::All => {
                spawn_all_mode_peer(
                    ctx,
                    peer_name,
                    peer_cfg,
                    conn_count,
                    Arc::clone(&next_dial_slot),
                    shared,
                    stop,
                )?;
            }
        }
    }
    Ok(())
}

fn spawn_all_mode_peer(
    ctx: &PluginRun,
    peer_name: &str,
    peer_cfg: &MeshPeerConfig,
    conn_count: usize,
    next_dial_slot: Arc<AtomicU32>,
    shared: DialerShared,
    stop: &CancellationToken,
) -> PluginResult {
    let mut static_endpoints: Vec<(String, SocketAddr)> = Vec::new();
    let mut seen_static: BTreeSet<(String, SocketAddr)> = BTreeSet::new();
    let mut dns_urls: Vec<String> = Vec::new();
    let mut seen_dns: BTreeSet<String> = BTreeSet::new();

    for url in &peer_cfg.urls {
        match parse_url_endpoint(url) {
            Ok(ParsedEndpoint::Static(addr)) => {
                if seen_static.insert((url.clone(), addr)) {
                    static_endpoints.push((url.clone(), addr));
                }
            }
            Ok(ParsedEndpoint::Dns { .. }) => {
                if seen_dns.insert(url.clone()) {
                    dns_urls.push(url.clone());
                }
            }
            Err(err) => {
                return Err(PluginError::config(err.to_string()));
            }
        }
    }

    let static_conns = static_endpoints.len().saturating_mul(conn_count);
    for (ep_idx, (url, addr)) in static_endpoints.into_iter().enumerate() {
        for conn_idx in 0..conn_count {
            let dial_slot = next_dial_slot.fetch_add(1, Ordering::Relaxed);
            let task_name = format!("mesh-dialer-{peer_name}-{ep_idx}-{conn_idx}");
            let ep_url = url.clone();
            let lane_shared = shared.clone();
            let lane_stop = stop.clone();
            ctx.spawn(&task_name, async move {
                drive_single_endpoint_dialer(
                    conn_idx,
                    dial_slot,
                    ep_url,
                    addr,
                    lane_shared,
                    lane_stop,
                )
                .await;
                Ok(())
            })?;
        }
    }

    if !dns_urls.is_empty() {
        let max_dns_endpoints =
            MAX_PEER_TOTAL_CONNECTIONS.saturating_sub(static_conns) / conn_count;
        if max_dns_endpoints == 0 {
            tracing::warn!(
                target: "kxed::mesh",
                peer = %peer_name,
                static_conns,
                limit = MAX_PEER_TOTAL_CONNECTIONS,
                "no remaining connection budget for DNS endpoints in dial_mode = \"all\""
            );
            return Ok(());
        }
        let task_name = format!("mesh-dns-reconciler-{peer_name}");
        let reconciler_stop = stop.clone();
        ctx.spawn(&task_name, async move {
            drive_dns_reconciler(
                dns_urls,
                conn_count,
                max_dns_endpoints,
                next_dial_slot,
                shared,
                reconciler_stop,
            )
            .await;
            Ok(())
        })?;
    }
    Ok(())
}
