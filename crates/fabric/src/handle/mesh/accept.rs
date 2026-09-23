use crate::handle::*;

pub(in crate::handle) async fn accept_loop(handle: FabricHandle, listener: TcpListener) {
    loop {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            _ = handle.inner.close_notify.notified() => return,
        };
        let Ok((mut stream, remote_addr)) = accepted else {
            if handle.inner.closed.load(Ordering::Acquire) {
                return;
            }
            continue;
        };
        #[cfg(test)]
        handle
            .inner
            .accepted_connections
            .fetch_add(1, Ordering::Relaxed);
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
            let remote = match tokio::time::timeout(
                Duration::from_secs(2),
                exchange_hello(
                    &mut stream,
                    local_hello(&child_handle.inner),
                    child_handle.inner.auth_key.as_ref(),
                    HandshakeRole::Responder,
                ),
            )
            .await
            {
                Ok(Ok(remote)) => remote,
                Ok(Err(err)) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                    child_handle
                        .inner
                        .metrics
                        .auth_reject
                        .fetch_add(1, Ordering::Relaxed);
                    tracing::warn!(%remote_addr, error = %err, "Fabric inbound handshake rejected");
                    return;
                }
                _ => return,
            };
            if !peer_is_current_and_allowed(&child_handle.inner, remote) {
                tracing::warn!(peer = %remote.node, %remote_addr, "rejected unknown or stale Fabric peer");
                return;
            }
            let session = Session::start(
                remote,
                stream,
                child_handle.inner.handler.clone(),
                session_accepting(&child_handle.inner),
                child_handle.inner.inbound.clone(),
                child_handle.inner.asks.clone(),
                child_handle.inner.acks.clone(),
                child_handle.inner.metrics.clone(),
                child_handle.inner.ask_handlers.clone(),
                session_failure_hook(&child_handle.inner),
            );
            install_session(&child_handle.inner, session);
        };
        let _ = register_task(&handle.inner, TaskKind::Work, "inbound-handshake", task);
    }
}
