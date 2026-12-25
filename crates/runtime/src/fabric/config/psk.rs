//! PSK 与轮换用接受钥的解析和校验。两条配置路径与 boot 复核都只调这里，错误只报字段路径，不回显密钥。

use super::FabricConfigError;
use super::boot::is_loopback;
use crate::fabric::auth::FabricKey;
use kxed_core::{ExposeSecret, SecretString};
use std::net::SocketAddr;

/// PSK 是 Noise 握手与 gossip AEAD 的唯一密钥材料，32 字节才与派生出的 256 位密钥强度相当；按 UTF-8 字节计，多字节字符不能凑短口令。
pub const MIN_PSK_BYTES: usize = 32;

/// `primary` 是发送钥：initiator 握手与 gossip 封装只用它。`accept` 只在接收侧多试一把，供滚动轮换期间与持另一把钥的进程互通，轮换流程见 `crates/runtime/docs/FABRIC-TRANSPORT.md`。
#[derive(Clone, Debug)]
pub struct FabricPsk {
    pub primary: SecretString,
    pub accept: Option<SecretString>,
}

impl FabricPsk {
    pub fn new(primary: SecretString) -> Self {
        Self {
            primary,
            accept: None,
        }
    }
}

pub(super) fn resolve(
    primary: Option<SecretString>,
    accept: Option<SecretString>,
) -> Result<Option<FabricPsk>, FabricConfigError> {
    let psk = match (primary, accept) {
        (None, None) => return Ok(None),
        (None, Some(_)) => {
            return Err(FabricConfigError::Invalid(
                "fabric.psk_accept requires fabric.psk".into(),
            ));
        }
        (Some(primary), accept) => FabricPsk { primary, accept },
    };
    validate(Some(&psk))?;
    Ok(Some(psk))
}

pub(super) fn validate(psk: Option<&FabricPsk>) -> Result<(), FabricConfigError> {
    let Some(psk) = psk else {
        return Ok(());
    };
    validate_secret("fabric.psk", &psk.primary)?;
    if let Some(accept) = &psk.accept {
        validate_secret("fabric.psk_accept", accept)?;
        let primary = FabricKey::from_secret(&psk.primary).key_id();
        if FabricKey::from_secret(accept).key_id() == primary {
            return Err(FabricConfigError::Invalid(
                "fabric.psk_accept must differ from fabric.psk".into(),
            ));
        }
    }
    Ok(())
}

fn validate_secret(field: &str, secret: &SecretString) -> Result<(), FabricConfigError> {
    let secret = secret.expose_secret();
    if secret.trim().is_empty() {
        return Err(FabricConfigError::Invalid(format!(
            "{field} cannot be empty; generate one with `openssl rand -hex 32`"
        )));
    }
    if secret.len() < MIN_PSK_BYTES {
        return Err(FabricConfigError::Invalid(format!(
            "{field} must be at least {MIN_PSK_BYTES} bytes; generate one with `openssl rand -hex 32`"
        )));
    }
    if kxed_core::crypto::is_weak_key_bytes(secret.as_bytes()) {
        return Err(FabricConfigError::Invalid(format!(
            "{field} is too weak (repeated bytes or placeholder pattern); generate a random key with `openssl rand -hex 32`"
        )));
    }
    Ok(())
}

/// 没有 seeds、未开启自动发现、也没显式写 bind 的单进程不会被当作 seed，公开常量派生的回环 key 只会让同机进程入网，这时换成进程内随机材料；显式 bind 或启用自动发现表示要组网，回环下共用回环 key。
pub(super) fn standalone_default(
    psk: Option<FabricPsk>,
    clustered: bool,
    binds: [Option<&str>; 2],
) -> Option<FabricPsk> {
    let explicit_bind = binds
        .into_iter()
        .flatten()
        .any(|bind| !bind.trim().is_empty());
    if psk.is_some() || clustered || explicit_bind {
        return psk;
    }
    let mut material = [0u8; MIN_PSK_BYTES];
    getrandom::fill(&mut material).expect("system CSPRNG for the standalone Fabric key");
    let hex: String = material.iter().map(|byte| format!("{byte:02x}")).collect();
    Some(FabricPsk::new(SecretString::from(hex)))
}

/// 回环默认 key 是公开常量，只能保护同一台主机内的进程；任一端点离开回环（含通配 bind）就必须有 PSK。
pub(super) fn require_psk_off_loopback(
    psk: Option<&FabricPsk>,
    endpoints: [SocketAddr; 4],
) -> Result<(), FabricConfigError> {
    if psk.is_some() || endpoints.iter().all(|addr| is_loopback(addr.ip())) {
        return Ok(());
    }
    Err(FabricConfigError::Invalid(
        "fabric.psk is required when Fabric binds or advertises a non-loopback address".into(),
    ))
}
