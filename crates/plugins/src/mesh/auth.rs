use crate::mesh::config::MeshE2eMode;
use crate::mesh::error::MeshError;
use crate::mesh::protocol::{
    HelloFrame, HelloRejectCode, CAP_E2E_REQUIRED, CAP_E2E_SUPPORTED, MESH_PROTOCOL_VERSION,
};
use kxed_core::{ExposeSecret, SecretString};
use subtle::ConstantTimeEq;

const MAC_KEY_CONTEXT: &str = "kxed-mesh-v2-hello-mac";
const MAX_CLOCK_SKEW_MS: u64 = 60_000;

/// 按本地 `MeshE2eMode` 生成握手能力位掩码。
pub(crate) fn capabilities_for_e2e_mode(mode: MeshE2eMode) -> u64 {
    match mode {
        MeshE2eMode::Off => 0,
        MeshE2eMode::Preferred => CAP_E2E_SUPPORTED,
        MeshE2eMode::Required => CAP_E2E_SUPPORTED | CAP_E2E_REQUIRED,
    }
}

/// 按本地策略与对端能力位执行对称 E2E 协商；任一方要求强制加密而对端不支持时 fail-closed 返回错误。
pub(crate) fn negotiate_e2e(
    local_mode: MeshE2eMode,
    peer_capabilities: u64,
) -> Result<bool, MeshError> {
    let local_supports = !matches!(local_mode, MeshE2eMode::Off);
    let local_requires = matches!(local_mode, MeshE2eMode::Required);
    let peer_supports = (peer_capabilities & CAP_E2E_SUPPORTED) != 0;
    let peer_requires = (peer_capabilities & CAP_E2E_REQUIRED) != 0;

    if peer_requires && !peer_supports {
        return Err(MeshError::AuthFailed {
            reason: "peer advertised CAP_E2E_REQUIRED without CAP_E2E_SUPPORTED".to_owned(),
        });
    }
    if local_requires && !peer_supports {
        return Err(MeshError::AuthFailed {
            reason: "local e2e_mode is required but peer does not support e2e encryption"
                .to_owned(),
        });
    }
    if peer_requires && !local_supports {
        return Err(MeshError::AuthFailed {
            reason: "peer requires e2e encryption but local e2e_mode is off".to_owned(),
        });
    }
    Ok(local_supports && peer_supports)
}

/// 构造带进程启动 ID、拨号泳道/代次、能力位、时间戳、随机 nonce 与 `blake3` keyed-MAC 的本地 `HelloFrame`。
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_hello(
    app_slug: &str,
    instance_id: &str,
    boot_id: [u8; 16],
    dial_slot: Option<u32>,
    conn_epoch: u64,
    capabilities: u64,
    psk: &SecretString,
) -> HelloFrame {
    let timestamp_ms = now_unix_ms();
    let nonce = *uuid::Uuid::new_v4().as_bytes();
    let mac = compute_mac(
        psk,
        MESH_PROTOCOL_VERSION,
        app_slug,
        instance_id,
        &boot_id,
        dial_slot,
        conn_epoch,
        capabilities,
        timestamp_ms,
        &nonce,
    );
    HelloFrame {
        protocol_version: MESH_PROTOCOL_VERSION,
        app_slug: app_slug.to_owned(),
        instance_id: instance_id.to_owned(),
        boot_id,
        dial_slot,
        conn_epoch,
        capabilities,
        timestamp_ms,
        nonce,
        mac,
    }
}

/// 校验对端 `HelloFrame`：协议版本、时钟偏差、白名单与主/旧 PSK 常量时间验签，返回匹配成功的 PSK。
pub(crate) fn verify_hello<'a>(
    hello: &HelloFrame,
    verify_keys: &[&'a SecretString],
    allow_peers: &[String],
) -> Result<&'a SecretString, (HelloRejectCode, MeshError)> {
    if hello.protocol_version != MESH_PROTOCOL_VERSION {
        return Err((
            HelloRejectCode::ProtocolMismatch,
            MeshError::AuthFailed {
                reason: format!(
                    "unsupported protocol version {} (expected {})",
                    hello.protocol_version, MESH_PROTOCOL_VERSION
                ),
            },
        ));
    }
    if hello.app_slug.trim().is_empty() || hello.instance_id.trim().is_empty() {
        return Err((
            HelloRejectCode::AuthFailed,
            MeshError::AuthFailed {
                reason: "empty app_slug or instance_id in hello".to_owned(),
            },
        ));
    }
    let now_ms = now_unix_ms();
    if now_ms.abs_diff(hello.timestamp_ms) > MAX_CLOCK_SKEW_MS {
        return Err((
            HelloRejectCode::AuthFailed,
            MeshError::AuthFailed {
                reason: "hello timestamp skew exceeds allowed window".to_owned(),
            },
        ));
    }
    let matched = verify_keys.iter().copied().find(|key| {
        let expected = compute_mac(
            key,
            hello.protocol_version,
            &hello.app_slug,
            &hello.instance_id,
            &hello.boot_id,
            hello.dial_slot,
            hello.conn_epoch,
            hello.capabilities,
            hello.timestamp_ms,
            &hello.nonce,
        );
        bool::from(expected.ct_eq(&hello.mac))
    });
    let Some(matched_psk) = matched else {
        return Err((
            HelloRejectCode::AuthFailed,
            MeshError::AuthFailed {
                reason: "invalid mesh PSK signature".to_owned(),
            },
        ));
    };
    if !allow_peers.is_empty() && !allow_peers.iter().any(|slug| slug == &hello.app_slug) {
        return Err((
            HelloRejectCode::PeerNotAllowed,
            MeshError::PeerNotAllowed {
                peer: hello.app_slug.clone(),
            },
        ));
    }
    Ok(matched_psk)
}

#[allow(clippy::too_many_arguments)]
fn compute_mac(
    psk: &SecretString,
    protocol_version: u16,
    app_slug: &str,
    instance_id: &str,
    boot_id: &[u8; 16],
    dial_slot: Option<u32>,
    conn_epoch: u64,
    capabilities: u64,
    timestamp_ms: u64,
    nonce: &[u8; 16],
) -> [u8; 32] {
    let derived = blake3::derive_key(MAC_KEY_CONTEXT, psk.expose_secret().as_bytes());
    let mut hasher = blake3::Hasher::new_keyed(&derived);
    hasher.update(&protocol_version.to_le_bytes());
    hasher.update(&(app_slug.len() as u32).to_le_bytes());
    hasher.update(app_slug.as_bytes());
    hasher.update(&(instance_id.len() as u32).to_le_bytes());
    hasher.update(instance_id.as_bytes());
    hasher.update(boot_id);
    match dial_slot {
        None => {
            hasher.update(&[0u8]);
        }
        Some(slot) => {
            hasher.update(&[1u8]);
            hasher.update(&slot.to_le_bytes());
        }
    }
    hasher.update(&conn_epoch.to_le_bytes());
    hasher.update(&capabilities.to_le_bytes());
    hasher.update(&timestamp_ms.to_le_bytes());
    hasher.update(nonce);
    *hasher.finalize().as_bytes()
}

pub(crate) use kxed_utils::time::now_unix_ms_u64 as now_unix_ms;
