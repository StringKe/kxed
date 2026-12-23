use super::endpoint::resolve_url_addrs;
use super::{
    is_non_resetting_error, sleep_backoff, wait_duplicate_direction, DialerShared,
    MAX_RECONNECT_BACKOFF, MIN_HEALTHY_SESSION,
};
use crate::mesh::error::MeshError;
use crate::mesh::session::run_session;
use crate::mesh::transport::dial_outbound_addr;
use crate::mesh::types::MeshDirection;
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

pub(super) async fn drive_failover_dialer(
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
