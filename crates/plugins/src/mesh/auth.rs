use crate::mesh::error::MeshError;
use crate::mesh::protocol::{HelloFrame, MESH_PROTOCOL_VERSION};
use kxed_core::{ExposeSecret, SecretString};
use std::time::{SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;

const MAC_KEY_CONTEXT: &str = "kxed-mesh-v1-hello-mac";
const MAX_CLOCK_SKEW_MS: u64 = 60_000;

/// 构造带当前时间戳、随机 nonce 与 `blake3` keyed-MAC 的本地 `HelloFrame`。
pub(crate) fn build_hello(app_slug: &str, instance_id: &str, psk: &SecretString) -> HelloFrame {
    let timestamp_ms = now_unix_ms();
    let nonce = *uuid::Uuid::new_v4().as_bytes();
    let mac = compute_mac(
        psk,
        MESH_PROTOCOL_VERSION,
        app_slug,
        instance_id,
        timestamp_ms,
        &nonce,
    );
    HelloFrame {
        protocol_version: MESH_PROTOCOL_VERSION,
        app_slug: app_slug.to_owned(),
        instance_id: instance_id.to_owned(),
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
) -> Result<&'a SecretString, MeshError> {
    if hello.protocol_version != MESH_PROTOCOL_VERSION {
        return Err(MeshError::AuthFailed {
            reason: format!(
                "unsupported protocol version {} (expected {})",
                hello.protocol_version, MESH_PROTOCOL_VERSION
            ),
        });
    }
    if hello.app_slug.trim().is_empty() || hello.instance_id.trim().is_empty() {
        return Err(MeshError::AuthFailed {
            reason: "empty app_slug or instance_id in hello".to_owned(),
        });
    }
    let now_ms = now_unix_ms();
    if now_ms.abs_diff(hello.timestamp_ms) > MAX_CLOCK_SKEW_MS {
        return Err(MeshError::AuthFailed {
            reason: "hello timestamp skew exceeds allowed window".to_owned(),
        });
    }
    let matched = verify_keys.iter().copied().find(|key| {
        let expected = compute_mac(
            key,
            hello.protocol_version,
            &hello.app_slug,
            &hello.instance_id,
            hello.timestamp_ms,
            &hello.nonce,
        );
        bool::from(expected.ct_eq(&hello.mac))
    });
    let Some(matched_psk) = matched else {
        return Err(MeshError::AuthFailed {
            reason: "invalid mesh PSK signature".to_owned(),
        });
    };
    if !allow_peers.is_empty() && !allow_peers.iter().any(|slug| slug == &hello.app_slug) {
        return Err(MeshError::PeerNotAllowed {
            peer: hello.app_slug.clone(),
        });
    }
    Ok(matched_psk)
}

fn compute_mac(
    psk: &SecretString,
    protocol_version: u16,
    app_slug: &str,
    instance_id: &str,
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
    hasher.update(&timestamp_ms.to_le_bytes());
    hasher.update(nonce);
    *hasher.finalize().as_bytes()
}

pub(crate) fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
