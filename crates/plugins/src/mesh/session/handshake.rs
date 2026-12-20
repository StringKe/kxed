use crate::mesh::auth::{build_hello, capabilities_for_e2e_mode, negotiate_e2e, verify_hello};
use crate::mesh::codec::{build_frame_codec, FrameDecoder, FrameEncoder};
use crate::mesh::error::MeshError;
use crate::mesh::protocol::{decode_frame, encode_frame, HelloRejectCode, MeshFrame};
use crate::mesh::session::SessionContext;
use crate::mesh::transport::{TransportReader, TransportWriter};
use crate::mesh::types::MeshDirection;

/// 双向 Hello 握手成功后的对端身份、代次与配对帧编解码器。
pub(super) struct HandshakeOutcome {
    pub(super) peer_slug: String,
    pub(super) instance_id: String,
    pub(super) boot_id: [u8; 16],
    pub(super) dial_slot: Option<u32>,
    pub(super) conn_epoch: u64,
    pub(super) encoder: FrameEncoder,
    pub(super) decoder: FrameDecoder,
}

/// 将对端发回的 `HelloReject { code, reason }` 映射为精确的 `MeshError`。
pub(super) fn map_hello_reject(
    code: HelloRejectCode,
    reason: String,
    peer_slug: &str,
    local_instance_id: &str,
) -> MeshError {
    match code {
        HelloRejectCode::InstanceIdConflict => {
            tracing::error!(
                target: "kxed::mesh",
                peer = %peer_slug,
                instance_id = %local_instance_id,
                reason = %reason,
                "mesh handshake rejected: instance_id conflict"
            );
            MeshError::InstanceIdConflict {
                peer: peer_slug.to_owned(),
                instance_id: local_instance_id.to_owned(),
            }
        }
        HelloRejectCode::DuplicateDirection => {
            tracing::warn!(
                target: "kxed::mesh",
                peer = %peer_slug,
                instance_id = %local_instance_id,
                reason = %reason,
                "mesh handshake rejected: duplicate direction (mutual dialing detected)"
            );
            MeshError::DuplicateDirection {
                peer: peer_slug.to_owned(),
            }
        }
        HelloRejectCode::PeerNotAllowed => MeshError::PeerNotAllowed {
            peer: peer_slug.to_owned(),
        },
        HelloRejectCode::AuthFailed
        | HelloRejectCode::ReplayedNonce
        | HelloRejectCode::ProtocolMismatch
        | HelloRejectCode::CapabilityMismatch
        | HelloRejectCode::StaleEpoch => MeshError::AuthFailed { reason },
    }
}

pub(super) fn reject_metric_label(code: HelloRejectCode) -> &'static str {
    match code {
        HelloRejectCode::ReplayedNonce => "replayed",
        HelloRejectCode::InstanceIdConflict => "instance_conflict",
        HelloRejectCode::DuplicateDirection => "duplicate_direction",
        HelloRejectCode::StaleEpoch => "stale_epoch",
        HelloRejectCode::AuthFailed
        | HelloRejectCode::PeerNotAllowed
        | HelloRejectCode::ProtocolMismatch
        | HelloRejectCode::CapabilityMismatch => "rejected",
    }
}

/// 握手完成进入加密/压缩编解码器后，用于注册仲裁阶段拒绝连接并发送结构化 `HelloReject`。
pub(super) async fn reject_post_handshake(
    writer: &mut TransportWriter,
    encoder: &mut FrameEncoder,
    code: HelloRejectCode,
    metric_result: &'static str,
    reason: &str,
) {
    metrics::counter!("kxed_mesh_handshakes_total", "result" => metric_result).increment(1);
    let frame = MeshFrame::HelloReject {
        code,
        reason: reason.to_owned(),
    };
    if let Ok(bytes) = encoder.encode(&frame) {
        let _ = writer.send_binary(bytes).await;
    }
    writer.close().await;
}

/// 执行双向 Hello 握手：发送本端 Hello、超时内接收对端 Hello、校验 PSK/出站身份/防重放窗口、协商 E2E 能力并派生编解码器。
pub(super) async fn perform_handshake(
    reader: &mut TransportReader,
    writer: &mut TransportWriter,
    direction: MeshDirection,
    ctx: &SessionContext,
) -> Result<HandshakeOutcome, MeshError> {
    let psk = ctx.config.psk.as_ref().ok_or_else(|| MeshError::Config {
        message: "mesh.psk is required".to_owned(),
    })?;
    let local_capabilities = capabilities_for_e2e_mode(ctx.effective_e2e_mode);
    let local_hello = build_hello(
        &ctx.local_slug,
        &ctx.local_instance_id,
        ctx.local_boot_id,
        ctx.dial_slot,
        ctx.conn_epoch,
        local_capabilities,
        psk,
    );
    let local_nonce = local_hello.nonce;
    let encoded_hello = encode_frame(&MeshFrame::Hello(local_hello), ctx.config.max_frame_bytes)?;
    writer.send_binary(encoded_hello).await?;

    let peer_bytes = tokio::time::timeout(ctx.config.handshake_timeout, reader.recv_binary())
        .await
        .map_err(|_| MeshError::AuthFailed {
            reason: "hello handshake timed out".to_owned(),
        })??
        .ok_or_else(|| MeshError::AuthFailed {
            reason: "peer closed connection before hello".to_owned(),
        })?;
    let peer_frame = decode_frame(&peer_bytes, ctx.config.max_frame_bytes)?;
    let peer_hello = match peer_frame {
        MeshFrame::Hello(hello) => hello,
        MeshFrame::HelloReject { code, reason } => {
            metrics::counter!(
                "kxed_mesh_handshakes_total",
                "result" => reject_metric_label(code)
            )
            .increment(1);
            writer.close().await;
            let peer = ctx.expected_peer_slug.as_deref().unwrap_or(&ctx.local_slug);
            return Err(map_hello_reject(code, reason, peer, &ctx.local_instance_id));
        }
        _ => {
            return reject_handshake(
                writer,
                HelloRejectCode::AuthFailed,
                "rejected",
                "expected hello frame",
                ctx.config.max_frame_bytes,
                MeshError::Protocol {
                    message: "first mesh frame must be Hello".to_owned(),
                },
            )
            .await;
        }
    };

    let verify_keys = ctx.config.verify_keys();
    let matched_psk = match verify_hello(&peer_hello, &verify_keys, &ctx.config.allow_peers) {
        Ok(key) => key.clone(),
        Err((code, err)) => {
            let reason = err.to_string();
            return reject_handshake(
                writer,
                code,
                reject_metric_label(code),
                &reason,
                ctx.config.max_frame_bytes,
                err,
            )
            .await;
        }
    };
    if let Some(expected) = &ctx.expected_peer_slug {
        if peer_hello.app_slug != *expected {
            let reason = format!(
                "peer app_slug `{}` does not match expected `{expected}`",
                peer_hello.app_slug
            );
            return reject_handshake(
                writer,
                HelloRejectCode::AuthFailed,
                "rejected",
                &reason,
                ctx.config.max_frame_bytes,
                MeshError::AuthFailed {
                    reason: reason.clone(),
                },
            )
            .await;
        }
    }
    if !ctx
        .registry
        .accepts_nonce(&peer_hello.app_slug, peer_hello.nonce)
    {
        let reason = "replayed hello nonce";
        return reject_handshake(
            writer,
            HelloRejectCode::ReplayedNonce,
            "replayed",
            reason,
            ctx.config.max_frame_bytes,
            MeshError::AuthFailed {
                reason: reason.to_owned(),
            },
        )
        .await;
    }

    let use_e2e = match negotiate_e2e(ctx.effective_e2e_mode, peer_hello.capabilities) {
        Ok(enabled) => enabled,
        Err(err) => {
            let reason = err.to_string();
            return reject_handshake(
                writer,
                HelloRejectCode::CapabilityMismatch,
                "rejected",
                &reason,
                ctx.config.max_frame_bytes,
                err,
            )
            .await;
        }
    };

    let (encoder, decoder) = build_frame_codec(
        ctx.config.max_frame_bytes,
        ctx.config.compression_threshold_bytes,
        use_e2e,
        psk,
        &matched_psk,
        direction,
        &local_nonce,
        &peer_hello.nonce,
    );

    Ok(HandshakeOutcome {
        peer_slug: peer_hello.app_slug,
        instance_id: peer_hello.instance_id,
        boot_id: peer_hello.boot_id,
        dial_slot: peer_hello.dial_slot,
        conn_epoch: peer_hello.conn_epoch,
        encoder,
        decoder,
    })
}

async fn reject_handshake<T>(
    writer: &mut TransportWriter,
    code: HelloRejectCode,
    metric_result: &'static str,
    reason: &str,
    max_frame_bytes: usize,
    err: MeshError,
) -> Result<T, MeshError> {
    metrics::counter!("kxed_mesh_handshakes_total", "result" => metric_result).increment(1);
    let frame = MeshFrame::HelloReject {
        code,
        reason: reason.to_owned(),
    };
    if let Ok(bytes) = encode_frame(&frame, max_frame_bytes) {
        let _ = writer.send_binary(bytes).await;
    }
    writer.close().await;
    Err(err)
}
