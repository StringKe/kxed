use super::backoff::WarnCause;
use super::{enable_liveness_bounds, has_current_session, install_session, session_admissible};
use crate::fabric::auth::HandshakeRole;
use crate::fabric::handle::{
    local_hello, peer_is_current_and_allowed, register_task, start_session, FabricHandle,
    MembershipProjection, TaskKind,
};
use crate::fabric::membership::LivePeer;
use crate::fabric::session::{
    admission_refused_error, confirm_admission, exchange_hello, hello_version_mismatch,
    is_admission_refused, PeerHello,
};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;

/// 较小 NodeId 一侧负责 dial。对端已宣告 Departing 的同一代次跳过拨号，避免在 phi 判死前每 tick 累加 `dial_failures`。
pub(in crate::fabric::handle) fn dial_due_peers(
    handle: &FabricHandle,
    peers: &MembershipProjection,
) {
    let now = Instant::now();
    for peer in peers.values() {
        if handle.inner.local_id >= peer.id
            || !peer_is_current_and_allowed(
                &handle.inner,
                PeerHello {
                    node: peer.id,
                    generation: peer.generation,
                    capabilities: peer.capabilities,
                    task_gates: peer.task_gates,
                },
            )
            || has_current_session(&handle.inner, peer)
            || handle.has_peer_departed(peer.id)
            || !handle.inner.dial_backoff.due(peer, now)
        {
            continue;
        }
        if !handle.inner.dialing.lock().insert(peer.id) {
            continue;
        }
        let dial_handle = handle.clone();
        let peer_id = peer.id;
        let peer = peer.clone();
        let task = async move {
            if let Err(error) = dial_peer(&dial_handle, peer.clone()).await {
                dial_handle
                    .inner
                    .metrics
                    .dial_failures
                    .fetch_add(1, Ordering::Relaxed);
                let backoff = &dial_handle.inner.dial_backoff;
                if is_admission_refused(&error) {
                    backoff.refused(&peer, Instant::now());
                    tracing::debug!(peer = %peer.id, %error, "Fabric outbound admission refused");
                } else {
                    let cause = WarnCause::of(&error);
                    let warn = backoff.failed(&peer, cause, Instant::now());
                    log_dial_failure(&peer, cause, warn, &error);
                }
            }
            dial_handle.inner.dialing.lock().remove(&peer_id);
        };
        if !register_task(&handle.inner, TaskKind::Work, "outbound-dial", task) {
            handle.inner.dialing.lock().remove(&peer_id);
        }
    }
}

fn log_dial_failure(
    peer: &LivePeer,
    cause: Option<WarnCause>,
    warn: Option<u64>,
    error: &std::io::Error,
) {
    let addr = peer.fabric_addr;
    match (cause, warn) {
        (Some(WarnCause::Auth), Some(suppressed)) => tracing::warn!(
            peer = %peer.id,
            %addr,
            %error,
            suppressed,
            "Fabric outbound handshake rejected"
        ),
        (Some(WarnCause::Version), Some(suppressed)) => tracing::warn!(
            peer = %peer.id,
            %addr,
            %error,
            suppressed,
            "Fabric Hello version mismatch; nodes on different wire versions cannot connect, replace the whole cluster in one batch"
        ),
        _ => tracing::debug!(peer = %peer.id, %addr, %error, "Fabric outbound dial failed"),
    }
}

pub(in crate::fabric::handle) async fn dial_peer(
    handle: &FabricHandle,
    peer: LivePeer,
) -> std::io::Result<()> {
    if has_current_session(&handle.inner, &peer) {
        return Ok(());
    }
    #[cfg(test)]
    handle.inner.dial_attempts.fetch_add(1, Ordering::Relaxed);
    let stream = tokio::time::timeout(Duration::from_secs(1), TcpStream::connect(peer.fabric_addr))
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "Fabric dial timeout"))??;
    enable_liveness_bounds(&stream);
    let hello = tokio::time::timeout(Duration::from_secs(2), async {
        let (mut stream, remote, shapes) = exchange_hello(
            stream,
            local_hello(&handle.inner),
            &handle.inner.wire_shapes,
            &handle.inner.fabric_keys,
            HandshakeRole::Initiator,
        )
        .await?;
        let admitted = remote.node == peer.id
            && remote.generation == peer.generation
            && remote.capabilities == peer.capabilities
            && session_admissible(&handle.inner, remote);
        confirm_admission(&mut stream, HandshakeRole::Initiator, admitted).await?;
        Ok::<_, std::io::Error>((stream, remote, shapes, admitted))
    })
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "Fabric hello timeout"))?;
    let (stream, remote, shapes) = match hello {
        Ok((stream, remote, shapes, true)) => (stream, remote, shapes),
        // 与接收侧拒绝同一口径：gossip 收敛前每次重拨都会走到这里，只计 dial 失败、日志到 debug。
        Ok((_, _, _, false)) => {
            return Err(admission_refused_error(
                "dialed Fabric peer was not admitted locally",
            ));
        }
        Err(error) => {
            if error.kind() == std::io::ErrorKind::PermissionDenied {
                handle
                    .inner
                    .metrics
                    .auth_reject
                    .fetch_add(1, Ordering::Relaxed);
            } else if hello_version_mismatch(&error).is_some() {
                handle
                    .inner
                    .metrics
                    .hello_version_mismatch
                    .fetch_add(1, Ordering::Relaxed);
            }
            return Err(error);
        }
    };
    let session = start_session(&handle.inner, remote, &shapes, stream);
    install_session(&handle.inner, session);
    Ok(())
}
