use crate::mesh::auth::{build_hello, verify_hello};
use crate::mesh::codec::{build_frame_codec, FrameDecoder, FrameEncoder};
use crate::mesh::error::MeshError;
use crate::mesh::protocol::{decode_frame, encode_frame, MeshFrame};
use crate::mesh::session::SessionContext;
use crate::mesh::transport::{TransportReader, TransportWriter};
use crate::mesh::types::MeshDirection;

/// 双向 Hello 握手成功后的对端身份与配对帧编解码器。
pub(super) struct HandshakeOutcome {
    pub(super) peer_slug: String,
    pub(super) instance_id: String,
    pub(super) encoder: FrameEncoder,
    pub(super) decoder: FrameDecoder,
}

/// 执行双向 Hello 握手：发送本端 Hello、超时内接收对端 Hello、校验 PSK/出站身份/防重放窗口，并派生编解码器。
pub(super) async fn perform_handshake(
    reader: &mut TransportReader,
    writer: &mut TransportWriter,
    direction: MeshDirection,
    ctx: &SessionContext,
) -> Result<HandshakeOutcome, MeshError> {
    let psk = ctx.config.psk.as_ref().ok_or_else(|| MeshError::Config {
        message: "mesh.psk is required".to_owned(),
    })?;
    let local_hello = build_hello(&ctx.local_slug, &ctx.local_instance_id, psk);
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
        MeshFrame::HelloReject { reason } => {
            metrics::counter!("kxed_mesh_handshakes_total", "result" => "rejected").increment(1);
            writer.close().await;
            return Err(MeshError::AuthFailed { reason });
        }
        _ => {
            return reject_handshake(
                writer,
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
        Err(err) => {
            let reason = err.to_string();
            return reject_handshake(writer, "rejected", &reason, ctx.config.max_frame_bytes, err)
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
            "replayed",
            reason,
            ctx.config.max_frame_bytes,
            MeshError::AuthFailed {
                reason: reason.to_owned(),
            },
        )
        .await;
    }
    metrics::counter!("kxed_mesh_handshakes_total", "result" => "ok").increment(1);

    let (encoder, decoder) = build_frame_codec(
        ctx.config.max_frame_bytes,
        ctx.config.compression_threshold_bytes,
        ctx.config.e2e_encryption,
        psk,
        &matched_psk,
        direction,
        &local_nonce,
        &peer_hello.nonce,
    );

    Ok(HandshakeOutcome {
        peer_slug: peer_hello.app_slug,
        instance_id: peer_hello.instance_id,
        encoder,
        decoder,
    })
}

async fn reject_handshake<T>(
    writer: &mut TransportWriter,
    metric_result: &'static str,
    reason: &str,
    max_frame_bytes: usize,
    err: MeshError,
) -> Result<T, MeshError> {
    metrics::counter!("kxed_mesh_handshakes_total", "result" => metric_result).increment(1);
    let frame = MeshFrame::HelloReject {
        reason: reason.to_owned(),
    };
    if let Ok(bytes) = encode_frame(&frame, max_frame_bytes) {
        let _ = writer.send_binary(bytes).await;
    }
    writer.close().await;
    Err(err)
}
