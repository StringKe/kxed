use super::backoff::WarnCause;
use super::enable_liveness_bounds;
use crate::fabric::auth::HandshakeRole;
use crate::fabric::handle::{
    install_session, local_hello, register_task, session_admissible, start_session, FabricHandle,
    Inner, TaskKind,
};
use crate::fabric::session::{confirm_admission, exchange_hello, hello_version_mismatch};
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;

/// fd 或内核缓冲耗尽时 accept 立刻再失败，不退避就会让一个 worker 空转到资源恢复。
const ACCEPT_ERROR_BACKOFF: Duration = Duration::from_secs(1);

pub(in crate::fabric::handle) async fn accept_loop(handle: FabricHandle, listener: TcpListener) {
    loop {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            _ = handle.inner.close_notify.notified() => return,
        };
        let (stream, remote_addr) = match accepted {
            Ok(accepted) => accepted,
            Err(error) => {
                if handle.inner.closed.load(Ordering::Acquire) {
                    return;
                }
                if !is_connection_error(&error) {
                    handle
                        .inner
                        .metrics
                        .accept_error
                        .fetch_add(1, Ordering::Relaxed);
                    tracing::error!(error = %error, "Fabric accept failed; retrying after backoff");
                    tokio::select! {
                        () = tokio::time::sleep(ACCEPT_ERROR_BACKOFF) => {}
                        _ = handle.inner.close_notify.notified() => return,
                    }
                }
                continue;
            }
        };
        #[cfg(test)]
        handle
            .inner
            .accepted_connections
            .fetch_add(1, Ordering::Relaxed);
        enable_liveness_bounds(&stream);
        let Ok(handshake) = handle.inner.handshakes.clone().try_acquire_owned() else {
            handle
                .inner
                .metrics
                .handshake_reject
                .fetch_add(1, Ordering::Relaxed);
            continue;
        };
        let child_handle = handle.clone();
        let task = async move {
            let _handshake = handshake;
            let outcome = tokio::time::timeout(Duration::from_secs(2), async {
                let (mut stream, remote, shapes) = exchange_hello(
                    stream,
                    local_hello(&child_handle.inner),
                    &child_handle.inner.wire_shapes,
                    &child_handle.inner.fabric_keys,
                    HandshakeRole::Responder,
                )
                .await?;
                let metrics = &child_handle.inner.metrics;
                metrics.keys.record_psk_accept(stream.key_slot());
                let admitted = session_admissible(&child_handle.inner, remote);
                confirm_admission(&mut stream, HandshakeRole::Responder, admitted).await?;
                Ok::<_, std::io::Error>((stream, remote, shapes, admitted))
            })
            .await;
            let (stream, remote, shapes) = match outcome {
                Ok(Ok((stream, remote, shapes, true))) => (stream, remote, shapes),
                Ok(Ok((_, remote, _, false))) => {
                    // 成员刚加入或刚换代时 gossip 尚未收敛，对端每次重拨都会走到这里，按次计数，日志降为 debug。
                    child_handle
                        .inner
                        .metrics
                        .accept_peer_reject
                        .fetch_add(1, Ordering::Relaxed);
                    tracing::debug!(peer = %remote.node, %remote_addr, "refused Fabric peer admission");
                    return;
                }
                Ok(Err(err)) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                    auth_rejected(&child_handle.inner, remote_addr, &err);
                    return;
                }
                Ok(Err(error)) if hello_version_mismatch(&error).is_some() => {
                    version_mismatch(&child_handle.inner, remote_addr, &error);
                    return;
                }
                // 发起方在接纳确认里拒绝了本机，与本机拒绝对端同属接纳条件不成立，不是握手 I/O 失败。
                Ok(Err(error)) if error.kind() == std::io::ErrorKind::ConnectionRefused => {
                    child_handle
                        .inner
                        .metrics
                        .accept_peer_reject
                        .fetch_add(1, Ordering::Relaxed);
                    tracing::debug!(%remote_addr, error = %error, "Fabric peer refused admission");
                    return;
                }
                Ok(Err(error)) => {
                    handshake_failed(&child_handle.inner);
                    tracing::debug!(%remote_addr, error = %error, "Fabric inbound handshake failed");
                    return;
                }
                Err(_) => {
                    handshake_failed(&child_handle.inner);
                    tracing::debug!(%remote_addr, "Fabric inbound handshake timed out");
                    return;
                }
            };
            let session = start_session(&child_handle.inner, remote, &shapes, stream);
            install_session(&child_handle.inner, session);
        };
        let _ = register_task(&handle.inner, TaskKind::Work, "inbound-handshake", task);
    }
}

fn handshake_failed(inner: &Inner) {
    inner
        .metrics
        .accept_handshake_failures
        .fetch_add(1, Ordering::Relaxed);
}

fn auth_rejected(inner: &Inner, addr: SocketAddr, error: &std::io::Error) {
    inner.metrics.auth_reject.fetch_add(1, Ordering::Relaxed);
    match inner
        .inbound_warnings
        .permit(WarnCause::Auth, Instant::now())
    {
        Some(suppressed) => {
            tracing::warn!(%addr, error = %error, suppressed, "Fabric inbound handshake rejected")
        }
        None => tracing::debug!(%addr, error = %error, "Fabric inbound handshake rejected"),
    }
}

/// 版本不一致不会随重拨自愈，按 warn 报出，否则滚动升级卡住时运维只看到通用握手失败。
fn version_mismatch(inner: &Inner, addr: SocketAddr, error: &std::io::Error) {
    inner
        .metrics
        .hello_version_mismatch
        .fetch_add(1, Ordering::Relaxed);
    match inner
        .inbound_warnings
        .permit(WarnCause::Version, Instant::now())
    {
        Some(suppressed) => tracing::warn!(
            %addr,
            error = %error,
            suppressed,
            "Fabric Hello version mismatch; nodes on different wire versions cannot connect, replace the whole cluster in one batch"
        ),
        None => tracing::debug!(%addr, error = %error, "Fabric Hello version mismatch"),
    }
}

/// 这些错误只属于那一条对端连接，listener 本身完好，立即取下一条。
fn is_connection_error(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::ConnectionRefused
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::ConnectionReset
    )
}
