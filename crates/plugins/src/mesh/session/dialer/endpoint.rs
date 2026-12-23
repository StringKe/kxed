use super::{
    is_non_resetting_error, sleep_backoff, wait_duplicate_direction, DialerShared,
    MAX_RECONNECT_BACKOFF, MIN_HEALTHY_SESSION,
};
use crate::mesh::error::MeshError;
use crate::mesh::session::run_session;
use crate::mesh::transport::dial_outbound_addr;
use crate::mesh::types::MeshDirection;
use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use url::Url;

pub(super) enum ParsedEndpoint {
    Static(SocketAddr),
    Dns { host: String, port: u16 },
}

pub(super) fn parse_url_endpoint(url: &str) -> Result<ParsedEndpoint, MeshError> {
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

pub(super) async fn resolve_url_addrs(
    url: &str,
    timeout: Duration,
) -> Result<Vec<SocketAddr>, MeshError> {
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

pub(super) async fn drive_single_endpoint_dialer(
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
                    Err(MeshError::DuplicateDirection { instance_id, .. }) => {
                        if wait_duplicate_direction(
                            &shared.registry,
                            &shared.peer_name,
                            &instance_id,
                            &stop,
                        )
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

pub(super) async fn drive_dns_reconciler(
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
