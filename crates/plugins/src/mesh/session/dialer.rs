use crate::mesh::config::{
    MeshConfig, MeshDialMode, MeshE2eMode, MeshPeerConfig, MAX_PEER_TOTAL_CONNECTIONS,
};
use crate::mesh::error::MeshError;
use crate::mesh::handlers::MeshHandlers;
use crate::mesh::registry::MeshRegistry;
use crate::mesh::session::{run_session, SessionContext};
use crate::mesh::transport::{build_tls_client_config, dial_outbound_addr};
use crate::mesh::types::MeshDirection;
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};
use kxed_core::AppCtx;
use rustls::ClientConfig;
use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use url::Url;

const MAX_RECONNECT_BACKOFF: Duration = Duration::from_secs(30);
const MIN_HEALTHY_SESSION: Duration = Duration::from_secs(1);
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
struct DialerShared {
    peer_name: String,
    local_slug: String,
    local_instance_id: String,
    local_boot_id: [u8; 16],
    effective_e2e_mode: MeshE2eMode,
    config: Arc<MeshConfig>,
    tls_config: Option<Arc<ClientConfig>>,
    handlers: Arc<MeshHandlers>,
    registry: Arc<MeshRegistry>,
    app_ctx: AppCtx,
}

impl DialerShared {
    fn session_ctx(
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

enum ParsedEndpoint {
    Static(SocketAddr),
    Dns { host: String, port: u16 },
}

fn parse_url_endpoint(url: &str) -> Result<ParsedEndpoint, MeshError> {
    let parsed = Url::parse(url).map_err(|err| MeshError::Config {
        message: format!("invalid mesh peer url `{url}`: {err}"),
    })?;
    let host = parsed.host_str().ok_or_else(|| MeshError::Config {
        message: format!("mesh peer url `{url}` missing host"),
    })?;
    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| MeshError::Config {
            message: format!("mesh peer url `{url}` missing port"),
        })?;
    let stripped = kxed_utils::net::strip_ipv6_brackets(host);
    if let Ok(ip) = stripped.parse::<IpAddr>() {
        return Ok(ParsedEndpoint::Static(SocketAddr::new(
            ip.to_canonical(),
            port,
        )));
    }
    Ok(ParsedEndpoint::Dns {
        host: stripped.to_owned(),
        port,
    })
}

async fn resolve_url_addrs(url: &str, timeout: Duration) -> Result<Vec<SocketAddr>, MeshError> {
    match parse_url_endpoint(url)? {
        ParsedEndpoint::Static(addr) => Ok(vec![addr]),
        ParsedEndpoint::Dns { host, port } => {
            let resolved =
                tokio::time::timeout(timeout, tokio::net::lookup_host((host.as_str(), port)))
                    .await
                    .map_err(|_| MeshError::ConnectionLost {
                        peer: url.to_owned(),
                        reason: "DNS lookup timed out".to_owned(),
                    })?
                    .map_err(|err| MeshError::ConnectionLost {
                        peer: url.to_owned(),
                        reason: format!("DNS lookup failed: {err}"),
                    })?;
            let mut addrs: Vec<SocketAddr> = resolved
                .map(|addr| SocketAddr::new(addr.ip().to_canonical(), addr.port()))
                .collect();
            addrs.sort_unstable();
            addrs.dedup();
            Ok(addrs)
        }
    }
}

fn is_non_resetting_error(err: &MeshError) -> bool {
    matches!(
        err,
        MeshError::AuthFailed { .. }
            | MeshError::PeerNotAllowed { .. }
            | MeshError::Protocol { .. }
            | MeshError::InstanceIdConflict { .. }
    )
}

/// 处理双向互拨让步：仅当本地确有健康入站会话时监听注销事件（带 30s 兜底巡检），避免死锁。
/// 返回 `true` 表示已让步并完成等待，调用方可重置退避并立刻复检。
async fn wait_duplicate_direction(
    registry: &MeshRegistry,
    peer_name: &str,
    stop: &CancellationToken,
) -> bool {
    let notify = registry.inbound_unregistered_notify();
    let notified = notify.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    if !registry.has_healthy_inbound(peer_name) {
        return false;
    }
    tokio::select! {
        () = stop.cancelled() => {}
        () = &mut notified => {}
        () = tokio::time::sleep(DUPLICATE_DIRECTION_POLL_INTERVAL) => {}
    }
    true
}

async fn sleep_backoff(backoff: Duration, stop: &CancellationToken) -> bool {
    let sleep_for = jittered_backoff(backoff);
    tokio::select! {
        () = stop.cancelled() => true,
        () = tokio::time::sleep(sleep_for) => false,
    }
}

async fn drive_failover_dialer(
    conn_idx: usize,
    dial_slot: u32,
    urls: Vec<String>,
    shared: DialerShared,
    stop: CancellationToken,
) {
    let base_backoff = shared.config.reconnect_backoff;
    let mut backoff = base_backoff;
    let mut url_cursor = conn_idx % urls.len();
    let mut conn_epoch: u64 = 0;

    while !stop.is_cancelled() {
        let mut candidates: Vec<(String, SocketAddr)> = Vec::new();
        let mut seen: BTreeSet<(String, SocketAddr)> = BTreeSet::new();
        for offset in 0..urls.len() {
            if stop.is_cancelled() {
                return;
            }
            let url = &urls[(url_cursor + offset) % urls.len()];
            match resolve_url_addrs(url, shared.config.dial_timeout).await {
                Ok(addrs) if !addrs.is_empty() => {
                    for addr in addrs {
                        if seen.insert((url.clone(), addr)) {
                            candidates.push((url.clone(), addr));
                        }
                    }
                }
                Ok(_) => {
                    tracing::debug!(
                        peer = %shared.peer_name,
                        conn_idx,
                        url = %url,
                        "mesh DNS lookup returned no addresses"
                    );
                }
                Err(err) => {
                    tracing::debug!(
                        peer = %shared.peer_name,
                        conn_idx,
                        url = %url,
                        error = %err,
                        "mesh URL resolution failed"
                    );
                }
            }
        }
        url_cursor = (url_cursor + 1) % urls.len();

        let candidate_count = candidates.len();
        let mut round_had_healthy = false;
        let mut tried_after_last_healthy: usize = 0;
        let mut drained_in_round: usize = 0;
        let mut yielded_duplicate = false;

        for (url, addr) in candidates {
            if stop.is_cancelled() {
                return;
            }
            match dial_outbound_addr(
                &url,
                addr,
                shared.config.dial_timeout,
                shared.config.max_frame_bytes,
                shared.tls_config.clone(),
            )
            .await
            {
                Ok((reader, writer)) => {
                    conn_epoch = conn_epoch.saturating_add(1);
                    let started_at = Instant::now();
                    let outcome = if candidate_count > 1 {
                        let drain_notify = Arc::new(Notify::new());
                        let drain_wait = drain_notify.notified();
                        tokio::pin!(drain_wait);
                        drain_wait.as_mut().enable();
                        let session_ctx = shared.session_ctx(
                            dial_slot,
                            conn_epoch,
                            Some(Arc::clone(&drain_notify)),
                            stop.clone(),
                        );
                        let mut handle = tokio::spawn(run_session(
                            reader,
                            writer,
                            MeshDirection::Outbound,
                            session_ctx,
                        ));
                        let pre_switched = tokio::select! {
                            biased;
                            () = stop.cancelled() => {
                                let _ = handle.await;
                                return;
                            }
                            join_res = &mut handle => {
                                let res = match join_res {
                                    Ok(res) => res,
                                    Err(err) => Err(MeshError::ConnectionLost {
                                        peer: shared.peer_name.clone(),
                                        reason: format!("outbound session task panicked: {err}"),
                                    }),
                                };
                                Some(res)
                            }
                            () = &mut drain_wait => {
                                tracing::debug!(
                                    peer = %shared.peer_name,
                                    conn_idx,
                                    url = %url,
                                    %addr,
                                    "outbound mesh peer draining; pre-switching to next candidate"
                                );
                                tokio::spawn(async move {
                                    let _ = handle.await;
                                });
                                None
                            }
                        };
                        match pre_switched {
                            None => {
                                drained_in_round += 1;
                                backoff = base_backoff;
                                round_had_healthy = true;
                                tried_after_last_healthy = 0;
                                continue;
                            }
                            Some(res) => res,
                        }
                    } else {
                        let session_ctx =
                            shared.session_ctx(dial_slot, conn_epoch, None, stop.clone());
                        run_session(reader, writer, MeshDirection::Outbound, session_ctx).await
                    };

                    let lived = started_at.elapsed();
                    match outcome {
                        Ok(()) => {
                            if lived >= MIN_HEALTHY_SESSION {
                                backoff = base_backoff;
                                round_had_healthy = true;
                                tried_after_last_healthy = 0;
                            } else {
                                tried_after_last_healthy += 1;
                            }
                        }
                        Err(MeshError::DuplicateDirection { .. }) => {
                            if wait_duplicate_direction(&shared.registry, &shared.peer_name, &stop)
                                .await
                            {
                                backoff = base_backoff;
                                yielded_duplicate = true;
                                break;
                            }
                            tried_after_last_healthy += 1;
                        }
                        Err(err) => {
                            if !is_non_resetting_error(&err) && lived >= MIN_HEALTHY_SESSION {
                                backoff = base_backoff;
                                round_had_healthy = true;
                                tried_after_last_healthy = 0;
                            } else {
                                tried_after_last_healthy += 1;
                            }
                            tracing::debug!(
                                peer = %shared.peer_name,
                                conn_idx,
                                url = %url,
                                %addr,
                                error = %err,
                                "outbound mesh session ended"
                            );
                        }
                    }
                }
                Err(err) => {
                    tried_after_last_healthy += 1;
                    tracing::debug!(
                        peer = %shared.peer_name,
                        conn_idx,
                        url = %url,
                        %addr,
                        error = %err,
                        "mesh dial failed"
                    );
                }
            }
        }

        if stop.is_cancelled() {
            return;
        }
        if yielded_duplicate {
            continue;
        }
        if round_had_healthy
            && tried_after_last_healthy == 0
            && candidate_count > 1
            && drained_in_round < candidate_count
        {
            continue;
        }
        if sleep_backoff(backoff, &stop).await {
            return;
        }
        backoff = backoff.saturating_mul(2).min(MAX_RECONNECT_BACKOFF);
    }
}

async fn drive_single_endpoint_dialer(
    conn_idx: usize,
    dial_slot: u32,
    url: String,
    addr: SocketAddr,
    shared: DialerShared,
    stop: CancellationToken,
) {
    let base_backoff = shared.config.reconnect_backoff;
    let mut backoff = base_backoff;
    let mut conn_epoch: u64 = 0;

    while !stop.is_cancelled() {
        match dial_outbound_addr(
            &url,
            addr,
            shared.config.dial_timeout,
            shared.config.max_frame_bytes,
            shared.tls_config.clone(),
        )
        .await
        {
            Ok((reader, writer)) => {
                conn_epoch = conn_epoch.saturating_add(1);
                let started_at = Instant::now();
                let session_ctx = shared.session_ctx(dial_slot, conn_epoch, None, stop.clone());
                let outcome =
                    run_session(reader, writer, MeshDirection::Outbound, session_ctx).await;
                let lived = started_at.elapsed();
                match outcome {
                    Ok(()) => {
                        if lived >= MIN_HEALTHY_SESSION {
                            backoff = base_backoff;
                        }
                    }
                    Err(MeshError::DuplicateDirection { .. }) => {
                        if wait_duplicate_direction(&shared.registry, &shared.peer_name, &stop)
                            .await
                        {
                            backoff = base_backoff;
                            continue;
                        }
                    }
                    Err(err) => {
                        if !is_non_resetting_error(&err) && lived >= MIN_HEALTHY_SESSION {
                            backoff = base_backoff;
                        }
                        tracing::debug!(
                            peer = %shared.peer_name,
                            conn_idx,
                            url = %url,
                            %addr,
                            error = %err,
                            "outbound mesh session ended"
                        );
                    }
                }
            }
            Err(err) => {
                tracing::debug!(
                    peer = %shared.peer_name,
                    conn_idx,
                    url = %url,
                    %addr,
                    error = %err,
                    "mesh dial failed"
                );
            }
        }

        if stop.is_cancelled() {
            return;
        }
        if sleep_backoff(backoff, &stop).await {
            return;
        }
        backoff = backoff.saturating_mul(2).min(MAX_RECONNECT_BACKOFF);
    }
}

async fn drive_dns_reconciler(
    dns_urls: Vec<String>,
    conn_count: usize,
    max_dns_endpoints: usize,
    next_dial_slot: Arc<AtomicU32>,
    shared: DialerShared,
    stop: CancellationToken,
) {
    let mut active: BTreeMap<(String, SocketAddr), CancellationToken> = BTreeMap::new();
    let mut last_resolved: BTreeMap<String, Vec<SocketAddr>> = BTreeMap::new();

    while !stop.is_cancelled() {
        for url in &dns_urls {
            if stop.is_cancelled() {
                break;
            }
            match resolve_url_addrs(url, shared.config.dial_timeout).await {
                Ok(addrs) if !addrs.is_empty() => {
                    last_resolved.insert(url.clone(), addrs);
                }
                Ok(_) => {
                    tracing::warn!(
                        target: "kxed::mesh",
                        peer = %shared.peer_name,
                        url = %url,
                        "mesh DNS refresh returned empty address list; keeping existing endpoints"
                    );
                }
                Err(err) => {
                    tracing::warn!(
                        target: "kxed::mesh",
                        peer = %shared.peer_name,
                        url = %url,
                        error = %err,
                        "mesh DNS refresh failed; keeping existing endpoints"
                    );
                }
            }
        }
        if stop.is_cancelled() {
            break;
        }

        let mut all_desired: Vec<(String, SocketAddr)> = Vec::new();
        let mut seen: BTreeSet<(String, SocketAddr)> = BTreeSet::new();
        for url in &dns_urls {
            if let Some(addrs) = last_resolved.get(url) {
                for &addr in addrs {
                    let key = (url.clone(), addr);
                    if seen.insert(key.clone()) {
                        all_desired.push(key);
                    }
                }
            }
        }
        if all_desired.len() > max_dns_endpoints {
            tracing::warn!(
                target: "kxed::mesh",
                peer = %shared.peer_name,
                resolved = all_desired.len(),
                limit = max_dns_endpoints,
                "mesh DNS endpoints exceed MAX_PEER_TOTAL_CONNECTIONS budget; truncating"
            );
            all_desired.truncate(max_dns_endpoints);
        }
        let desired_set: BTreeSet<(String, SocketAddr)> = all_desired.into_iter().collect();

        let removed: Vec<(String, SocketAddr)> = active
            .keys()
            .filter(|key| !desired_set.contains(*key))
            .cloned()
            .collect();
        for key in removed {
            if let Some(ep_stop) = active.remove(&key) {
                ep_stop.cancel();
            }
        }

        for (url, addr) in desired_set {
            if active.contains_key(&(url.clone(), addr)) {
                continue;
            }
            let ep_stop = stop.child_token();
            active.insert((url.clone(), addr), ep_stop.clone());
            for conn_idx in 0..conn_count {
                let dial_slot = next_dial_slot.fetch_add(1, Ordering::Relaxed);
                let ep_url = url.clone();
                let ep_shared = shared.clone();
                let lane_stop = ep_stop.clone();
                tokio::spawn(drive_single_endpoint_dialer(
                    conn_idx, dial_slot, ep_url, addr, ep_shared, lane_stop,
                ));
            }
        }

        tokio::select! {
            () = stop.cancelled() => break,
            () = tokio::time::sleep(shared.config.dns_refresh_interval) => {}
        }
    }

    for (_, ep_stop) in active {
        ep_stop.cancel();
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
