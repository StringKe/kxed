use super::ActiveTaskGuard;
use crate::mesh::config::MeshConfig;
use crate::mesh::handlers::MeshHandlers;
use crate::mesh::protocol::MESH_SUBPROTOCOL;
use crate::mesh::registry::{InboundConnectionGuard, MeshRegistry};
use crate::mesh::transport::{MeshStreamIo, split_ws, ws_config};
use crate::mesh::types::MeshDirection;
use kxed_core::AppCtx;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::tungstenite::Error as WsError;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::{HeaderValue, StatusCode};
use tokio_util::sync::CancellationToken;

const PEEK_HEADER_BUF_BYTES: usize = 4096;

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_inbound_connection(
    mut tcp: TcpStream,
    peer_ip: IpAddr,
    config: Arc<MeshConfig>,
    tls_acceptor: Option<TlsAcceptor>,
    local_slug: String,
    local_instance_id: String,
    local_boot_id: [u8; 16],
    handlers: Arc<MeshHandlers>,
    registry: Arc<MeshRegistry>,
    app_ctx: AppCtx,
    session_stop: CancellationToken,
    _conn_guard: InboundConnectionGuard,
    _task_guard: ActiveTaskGuard,
) {
    let started = Instant::now();
    let total_budget = config.handshake_timeout;

    let io = if let Some(acceptor) = tls_acceptor {
        let remaining = total_budget.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            metrics::counter!("kxed_mesh_rejects_total", "reason" => "handshake_timeout")
                .increment(1);
            return;
        }
        let tls_result = tokio::select! {
            biased;
            () = session_stop.cancelled() => return,
            res = tokio::time::timeout(remaining, acceptor.accept(tcp)) => res,
        };
        match tls_result {
            Ok(Ok(tls)) => MeshStreamIo::ServerTls(Box::new(tls)),
            Ok(Err(err)) => {
                metrics::counter!("kxed_mesh_rejects_total", "reason" => "tls_handshake_failed")
                    .increment(1);
                tracing::debug!(
                    target: "kxed::mesh",
                    %peer_ip,
                    error = %err,
                    "mesh inbound TLS handshake failed"
                );
                return;
            }
            Err(_) => {
                metrics::counter!("kxed_mesh_rejects_total", "reason" => "handshake_timeout")
                    .increment(1);
                tracing::debug!(
                    target: "kxed::mesh",
                    %peer_ip,
                    "mesh inbound TLS handshake timed out"
                );
                return;
            }
        }
    } else {
        let remaining = total_budget.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            metrics::counter!("kxed_mesh_rejects_total", "reason" => "handshake_timeout")
                .increment(1);
            return;
        }
        if !preflight_plain_http(&mut tcp, &config.path, remaining, &session_stop).await {
            return;
        }
        MeshStreamIo::Plain(tcp)
    };

    let remaining = total_budget.saturating_sub(started.elapsed());
    if remaining.is_zero() {
        metrics::counter!("kxed_mesh_rejects_total", "reason" => "handshake_timeout").increment(1);
        return;
    }

    let expected_path = config.path.clone();
    let ws_cfg = ws_config(config.max_frame_bytes);
    #[allow(clippy::result_large_err)]
    let upgrade_future = tokio_tungstenite::accept_hdr_async_with_config(
        io,
        move |request: &Request, mut response: Response| {
            if request.uri().path() != expected_path {
                metrics::counter!("kxed_mesh_rejects_total", "reason" => "path_mismatch")
                    .increment(1);
                return Err(http_error_response(
                    StatusCode::NOT_FOUND,
                    "mesh endpoint not found",
                ));
            }
            let has_subprotocol = request
                .headers()
                .get_all("sec-websocket-protocol")
                .iter()
                .filter_map(|value| value.to_str().ok())
                .flat_map(|value| value.split(','))
                .map(str::trim)
                .any(|protocol| protocol == MESH_SUBPROTOCOL);
            if !has_subprotocol {
                metrics::counter!("kxed_mesh_rejects_total", "reason" => "subprotocol_mismatch")
                    .increment(1);
                return Err(http_error_response(
                    StatusCode::UPGRADE_REQUIRED,
                    "kxed mesh endpoint requires Sec-WebSocket-Protocol: kxed-mesh-v1",
                ));
            }
            response.headers_mut().insert(
                "Sec-WebSocket-Protocol",
                HeaderValue::from_static(MESH_SUBPROTOCOL),
            );
            Ok(response)
        },
        Some(ws_cfg),
    );

    let ws_stream = match tokio::select! {
        biased;
        () = session_stop.cancelled() => return,
        res = tokio::time::timeout(remaining, Box::pin(upgrade_future)) => res,
    } {
        Ok(Ok(stream)) => stream,
        Ok(Err(WsError::Http(_))) => return,
        Ok(Err(err)) => {
            metrics::counter!("kxed_mesh_rejects_total", "reason" => "ws_upgrade_failed")
                .increment(1);
            tracing::debug!(
                target: "kxed::mesh",
                %peer_ip,
                error = %err,
                "mesh inbound WebSocket upgrade failed"
            );
            return;
        }
        Err(_) => {
            metrics::counter!("kxed_mesh_rejects_total", "reason" => "handshake_timeout")
                .increment(1);
            tracing::debug!(
                target: "kxed::mesh",
                %peer_ip,
                "mesh inbound WebSocket upgrade timed out"
            );
            return;
        }
    };

    let (reader, writer) = split_ws(ws_stream);
    let session_ctx = crate::mesh::session::SessionContext {
        local_slug,
        local_instance_id,
        local_boot_id,
        dial_slot: None,
        conn_epoch: 0,
        expected_peer_slug: None,
        effective_e2e_mode: config.e2e_mode,
        peer_drain_notify: None,
        config,
        handlers,
        registry,
        app_ctx,
        stop: session_stop,
    };
    if let Err(err) = Box::pin(crate::mesh::session::run_session(
        reader,
        writer,
        MeshDirection::Inbound,
        session_ctx,
    ))
    .await
    {
        tracing::debug!(
            target: "kxed::mesh",
            %peer_ip,
            error = %err,
            "inbound mesh session ended"
        );
    }
}

/// 明文连接上非破坏性窥探首包请求头：对普通非 WebSocket HTTP 请求明确返回 426，对错路径明确返回 404；
/// 合法升级请求或分片头不消费任何字节，直接交由 `accept_hdr_async_with_config` 完成升级。
async fn preflight_plain_http(
    tcp: &mut TcpStream,
    expected_path: &str,
    remaining: Duration,
    stop: &CancellationToken,
) -> bool {
    let mut buf = vec![0u8; PEEK_HEADER_BUF_BYTES];
    let peeked = tokio::select! {
        biased;
        () = stop.cancelled() => return false,
        res = tokio::time::timeout(remaining, tcp.peek(&mut buf)) => res,
    };
    let n = match peeked {
        Ok(Ok(0)) => return false,
        Ok(Ok(n)) => n,
        Ok(Err(_)) => return false,
        Err(_) => {
            metrics::counter!("kxed_mesh_rejects_total", "reason" => "handshake_timeout")
                .increment(1);
            return false;
        }
    };

    let Some(header_end) = buf[..n].windows(4).position(|w| w == b"\r\n\r\n") else {
        return true;
    };
    let Ok(header_text) = std::str::from_utf8(&buf[..header_end]) else {
        return true;
    };
    let mut lines = header_text.split("\r\n");
    let Some(request_line) = lines.next() else {
        return true;
    };
    let mut parts = request_line.split_ascii_whitespace();
    let (Some(method), Some(target), Some(_version)) = (parts.next(), parts.next(), parts.next())
    else {
        return true;
    };
    let path = target.split('?').next().unwrap_or(target);
    if path != expected_path {
        metrics::counter!("kxed_mesh_rejects_total", "reason" => "path_mismatch").increment(1);
        write_plain_http_error(tcp, StatusCode::NOT_FOUND, "mesh endpoint not found").await;
        return false;
    }

    let mut has_upgrade_ws = false;
    let mut has_conn_upgrade = false;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("upgrade") {
                if value
                    .split(',')
                    .any(|token| token.trim().eq_ignore_ascii_case("websocket"))
                {
                    has_upgrade_ws = true;
                }
            } else if name.trim().eq_ignore_ascii_case("connection")
                && value
                    .split([',', ' ', '\t'])
                    .any(|token| token.eq_ignore_ascii_case("upgrade"))
            {
                has_conn_upgrade = true;
            }
        }
    }

    if !method.eq_ignore_ascii_case("GET") || !has_upgrade_ws || !has_conn_upgrade {
        metrics::counter!("kxed_mesh_rejects_total", "reason" => "not_websocket").increment(1);
        write_plain_http_error(
            tcp,
            StatusCode::UPGRADE_REQUIRED,
            "kxed mesh endpoint requires WebSocket upgrade",
        )
        .await;
        return false;
    }

    true
}

async fn write_plain_http_error(tcp: &mut TcpStream, status: StatusCode, body: &str) {
    let reason = status.canonical_reason().unwrap_or("Error");
    let extra_headers = if status == StatusCode::UPGRADE_REQUIRED {
        "Upgrade: websocket\r\nConnection: close\r\n"
    } else {
        "Connection: close\r\n"
    };
    let raw = format!(
        "HTTP/1.1 {} {reason}\r\n{extra_headers}Content-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\n\r\n{body}",
        status.as_u16(),
        body.len()
    );
    let _ = tcp.write_all(raw.as_bytes()).await;
    let _ = tcp.flush().await;
    let _ = tcp.shutdown().await;
}

fn http_error_response(status: StatusCode, body: &'static str) -> ErrorResponse {
    let mut builder = Response::builder()
        .status(status)
        .header("Content-Type", "text/plain; charset=utf-8")
        .header("Content-Length", body.len().to_string())
        .header("Connection", "close");
    if status == StatusCode::UPGRADE_REQUIRED {
        builder = builder.header("Upgrade", "websocket");
    }
    builder
        .body(Some(body.to_owned()))
        .expect("static HTTP error response must be valid")
}
