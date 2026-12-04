use crate::mesh::config::{MeshConfig, MeshPeerConfig};
use crate::mesh::handlers::MeshHandlers;
use crate::mesh::registry::MeshRegistry;
use crate::mesh::session::{run_session, SessionContext};
use crate::mesh::transport::dial_outbound;
use crate::mesh::types::MeshDirection;
use kxed_core::AppCtx;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const MAX_RECONNECT_BACKOFF: Duration = Duration::from_secs(30);

#[allow(clippy::too_many_arguments)]
pub(crate) async fn drive_dialer(
    peer_name: String,
    peer_cfg: MeshPeerConfig,
    local_slug: String,
    local_instance_id: String,
    config: Arc<MeshConfig>,
    handlers: Arc<MeshHandlers>,
    registry: Arc<MeshRegistry>,
    app_ctx: AppCtx,
    stop: CancellationToken,
) {
    let base_backoff = config.reconnect_backoff;
    let mut backoff = base_backoff;
    let mut url_index = 0usize;

    while !stop.is_cancelled() {
        let url = &peer_cfg.urls[url_index % peer_cfg.urls.len()];
        url_index = url_index.wrapping_add(1);

        match dial_outbound(url).await {
            Ok((reader, writer)) => {
                backoff = base_backoff;
                let session_ctx = SessionContext {
                    local_slug: local_slug.clone(),
                    local_instance_id: local_instance_id.clone(),
                    config: Arc::clone(&config),
                    handlers: Arc::clone(&handlers),
                    registry: Arc::clone(&registry),
                    app_ctx: app_ctx.clone(),
                    stop: stop.clone(),
                };
                if let Err(err) =
                    run_session(reader, writer, MeshDirection::Outbound, session_ctx).await
                {
                    tracing::debug!(peer = %peer_name, url = %url, error = %err, "outbound mesh session ended");
                }
            }
            Err(err) => {
                tracing::debug!(peer = %peer_name, url = %url, error = %err, "mesh dial failed");
            }
        }

        if stop.is_cancelled() {
            return;
        }
        tokio::select! {
            () = stop.cancelled() => return,
            () = tokio::time::sleep(backoff) => {}
        }
        backoff = backoff.saturating_mul(2).min(MAX_RECONNECT_BACKOFF);
    }
}
