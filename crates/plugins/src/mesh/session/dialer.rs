use crate::mesh::config::{MeshConfig, MeshPeerConfig};
use crate::mesh::handlers::MeshHandlers;
use crate::mesh::registry::MeshRegistry;
use crate::mesh::session::{run_session, SessionContext};
use crate::mesh::transport::{build_tls_client_config, dial_outbound};
use crate::mesh::types::MeshDirection;
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};
use kxed_core::AppCtx;
use rustls::ClientConfig;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const MAX_RECONNECT_BACKOFF: Duration = Duration::from_secs(30);

/// Equal Jitter 退避：`[backoff / 2, backoff]` 均匀随机抖动，防止公网断线重连风暴。
pub(crate) fn jittered_backoff(backoff: Duration) -> Duration {
    let total_ms = backoff.as_millis().min(u64::MAX as u128) as u64;
    let half = total_ms / 2;
    let span = total_ms.saturating_sub(half);
    if span == 0 {
        return backoff;
    }
    let mut raw = [0u8; 8];
    let jitter = if getrandom::fill(&mut raw).is_ok() {
        u64::from_le_bytes(raw) % (span + 1)
    } else {
        span
    };
    Duration::from_millis(half.saturating_add(jitter))
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn drive_dialer(
    peer_name: String,
    conn_idx: usize,
    peer_cfg: MeshPeerConfig,
    local_slug: String,
    local_instance_id: String,
    config: Arc<MeshConfig>,
    tls_config: Option<Arc<ClientConfig>>,
    handlers: Arc<MeshHandlers>,
    registry: Arc<MeshRegistry>,
    app_ctx: AppCtx,
    stop: CancellationToken,
) {
    let base_backoff = config.reconnect_backoff;
    let mut backoff = base_backoff;
    let mut url_index = conn_idx % peer_cfg.urls.len();

    while !stop.is_cancelled() {
        let url = &peer_cfg.urls[url_index % peer_cfg.urls.len()];
        url_index = url_index.wrapping_add(1);

        match dial_outbound(url, config.dial_timeout, tls_config.clone()).await {
            Ok((reader, writer)) => {
                let session_ctx = SessionContext {
                    local_slug: local_slug.clone(),
                    local_instance_id: local_instance_id.clone(),
                    expected_peer_slug: Some(peer_name.clone()),
                    config: Arc::clone(&config),
                    handlers: Arc::clone(&handlers),
                    registry: Arc::clone(&registry),
                    app_ctx: app_ctx.clone(),
                    stop: stop.clone(),
                };
                match run_session(reader, writer, MeshDirection::Outbound, session_ctx).await {
                    Ok(()) => {
                        backoff = base_backoff;
                    }
                    Err(err) => {
                        if !matches!(
                            err,
                            crate::mesh::error::MeshError::AuthFailed { .. }
                                | crate::mesh::error::MeshError::PeerNotAllowed { .. }
                                | crate::mesh::error::MeshError::Protocol { .. }
                        ) {
                            backoff = base_backoff;
                        }
                        tracing::debug!(
                            peer = %peer_name,
                            conn_idx,
                            url = %url,
                            error = %err,
                            "outbound mesh session ended"
                        );
                    }
                }
            }
            Err(err) => {
                tracing::debug!(
                    peer = %peer_name,
                    conn_idx,
                    url = %url,
                    error = %err,
                    "mesh dial failed"
                );
            }
        }

        if stop.is_cancelled() {
            return;
        }
        let sleep_for = jittered_backoff(backoff);
        tokio::select! {
            () = stop.cancelled() => return,
            () = tokio::time::sleep(sleep_for) => {}
        }
        backoff = backoff.saturating_mul(2).min(MAX_RECONNECT_BACKOFF);
    }
}

/// 按 `peers.<slug>.connections` 并发拉起全部出站拨号任务。
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_peer_dialers(
    ctx: &PluginRun,
    config: &Arc<MeshConfig>,
    local_slug: &str,
    local_instance_id: &str,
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
        let conn_count = peer_cfg.connections.max(1);
        for conn_idx in 0..conn_count {
            let task_name = format!("mesh-dialer-{peer_name}-{conn_idx}");
            let peer_label = peer_name.clone();
            let dial_peer = peer_cfg.clone();
            let dial_slug = local_slug.to_owned();
            let dial_instance = local_instance_id.to_owned();
            let dial_cfg = Arc::clone(config);
            let dial_tls = tls_config.clone();
            let dial_handlers = Arc::clone(handlers);
            let dial_registry = Arc::clone(registry);
            let dial_ctx = app_ctx.clone();
            let dial_stop = stop.clone();
            ctx.spawn(&task_name, async move {
                drive_dialer(
                    peer_label,
                    conn_idx,
                    dial_peer,
                    dial_slug,
                    dial_instance,
                    dial_cfg,
                    dial_tls,
                    dial_handlers,
                    dial_registry,
                    dial_ctx,
                    dial_stop,
                )
                .await;
                Ok(())
            })?;
        }
    }
    Ok(())
}
