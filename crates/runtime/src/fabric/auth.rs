use kxed_core::ExposeSecret;
use kxed_core::SecretString;

const ROOT_CONTEXT: &str = "kxed-fabric-psk-v8";
const NOISE_CONTEXT: &str = "kxed-fabric-noise-psk-v8";
const GOSSIP_CONTEXT: &str = "kxed-fabric-gossip-key-v8";
const KEY_ID_CONTEXT: &str = "kxed-fabric-key-id-v8";
/// 短于 `MIN_PSK_BYTES`，任何合法配置的 PSK 都不会派生出同一把回环 key。
const LOOPBACK_MATERIAL: &[u8] = b"kxed-fabric-loopback-only";
pub const KEY_ID_LEN: usize = 8;
pub const SALT_LEN: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandshakeRole {
    Initiator,
    Responder,
}

/// Fabric 全部密钥材料的根。只保存 blake3 派生后的根，不保存 PSK 原文；
/// 每种用途各用一个 context 派生，彼此独立。
#[derive(Clone)]
pub struct FabricKey {
    root: [u8; 32],
}

impl FabricKey {
    pub fn from_secret(secret: &SecretString) -> Self {
        Self::from_material(secret.expose_secret().as_bytes())
    }

    /// 未配置 PSK 时的回环 key：配置校验只允许四个端点都是回环地址时不配 PSK，走与 PSK 相同的加密路径。
    pub fn loopback() -> Self {
        Self::from_material(LOOPBACK_MATERIAL)
    }

    fn from_material(material: &[u8]) -> Self {
        Self {
            root: blake3::derive_key(ROOT_CONTEXT, material),
        }
    }

    pub fn noise_psk(&self) -> [u8; 32] {
        blake3::derive_key(NOISE_CONTEXT, &self.root)
    }

    /// gossip 组密钥绑定 cluster_id：同一 PSK 的两个集群互相解不开对方的报文。
    pub fn gossip_key(&self, cluster_id: &str) -> [u8; 32] {
        let mut material = Vec::with_capacity(33 + cluster_id.len());
        material.extend_from_slice(&self.root);
        material.push(0);
        material.extend_from_slice(cluster_id.as_bytes());
        blake3::derive_key(GOSSIP_CONTEXT, &material)
    }

    /// 只用于识别「同集群、不同密钥」，不参与加密。
    pub fn key_id(&self) -> [u8; KEY_ID_LEN] {
        let digest = blake3::derive_key(KEY_ID_CONTEXT, &self.root);
        let mut id = [0u8; KEY_ID_LEN];
        id.copy_from_slice(&digest[..KEY_ID_LEN]);
        id
    }
}

impl Drop for FabricKey {
    fn drop(&mut self) {
        self.root.fill(0);
    }
}

/// 认证成功用的是哪把钥。指标按它分序列：轮换收尾前 `Accept` 必须停止增长。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySlot {
    Primary = 0,
    Accept = 1,
}

impl KeySlot {
    pub const ALL: [KeySlot; 2] = [KeySlot::Primary, KeySlot::Accept];

    pub fn label(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Accept => "accept",
        }
    }
}

/// 发送一律用 primary；接收按 primary、accept 的顺序试，任一把通过即认证成功。
#[derive(Clone)]
pub struct FabricKeyring {
    primary: FabricKey,
    accept: Option<FabricKey>,
}

impl FabricKeyring {
    /// 未配置 PSK 时只有回环 key，回环 key 永远不进入 accept。
    pub fn for_config(psk: Option<&crate::fabric::FabricPsk>) -> Self {
        match psk {
            None => Self::single(FabricKey::loopback()),
            Some(psk) => Self {
                primary: FabricKey::from_secret(&psk.primary),
                accept: psk.accept.as_ref().map(FabricKey::from_secret),
            },
        }
    }

    pub fn single(primary: FabricKey) -> Self {
        Self {
            primary,
            accept: None,
        }
    }

    pub fn primary(&self) -> &FabricKey {
        &self.primary
    }

    pub fn has_accept(&self) -> bool {
        self.accept.is_some()
    }

    /// 回环默认 key 由公开常量派生，同机任何能访问回环的进程都能用它入网。
    pub fn is_loopback_default(&self) -> bool {
        self.accept.is_none() && self.primary.key_id() == FabricKey::loopback().key_id()
    }

    pub fn candidates(&self) -> impl Iterator<Item = (KeySlot, &FabricKey)> {
        std::iter::once((KeySlot::Primary, &self.primary))
            .chain(self.accept.iter().map(|key| (KeySlot::Accept, key)))
    }
}

/// salt 决定每个进程实例的 gossip 发送 key，只用系统 CSPRNG；熵源不可用时直接 panic，可预测的 salt 会让重启后的计数器 nonce 与前代实例重叠。
pub fn generate_salt() -> [u8; SALT_LEN] {
    let mut salt = [0u8; SALT_LEN];
    getrandom::fill(&mut salt).expect("system CSPRNG for the Fabric gossip salt");
    salt
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derivation_is_deterministic() {
        let secret = SecretString::from("test-password-1234-test-password-1234");
        let (left, right) = (
            FabricKey::from_secret(&secret),
            FabricKey::from_secret(&secret),
        );
        assert_eq!(left.noise_psk(), right.noise_psk());
        assert_eq!(left.gossip_key("kxed"), right.gossip_key("kxed"));
        assert_eq!(left.key_id(), right.key_id());
    }

    #[test]
    fn each_purpose_derives_an_independent_key() {
        let key = FabricKey::from_secret(&SecretString::from("purpose-secret-1234-purpose-secret"));
        let noise = key.noise_psk();
        let gossip = key.gossip_key("kxed");
        assert_ne!(noise, gossip);
        assert_ne!(noise[..KEY_ID_LEN], key.key_id());
        assert_ne!(gossip[..KEY_ID_LEN], key.key_id());
        assert_ne!(gossip, key.gossip_key("kxed-staging"));
    }

    #[test]
    fn the_loopback_key_differs_from_every_configured_psk() {
        let loopback = FabricKey::loopback();
        let configured =
            FabricKey::from_secret(&SecretString::from("kxed-fabric-loopback-only-and-more"));
        assert_ne!(loopback.noise_psk(), configured.noise_psk());
        assert_ne!(loopback.key_id(), configured.key_id());
        assert!(LOOPBACK_MATERIAL.len() < crate::fabric::MIN_PSK_BYTES);
    }

    #[test]
    fn the_keyring_tries_primary_before_accept_and_never_accepts_the_loopback_key() {
        let psk = crate::fabric::FabricPsk {
            primary: SecretString::from("keyring-primary-0123456789abcdefgh"),
            accept: Some(SecretString::from("keyring-accept-0123456789abcdefghi")),
        };
        let keyring = FabricKeyring::for_config(Some(&psk));
        let slots: Vec<_> = keyring
            .candidates()
            .map(|(slot, key)| (slot, key.key_id()))
            .collect();
        assert_eq!(
            slots,
            [
                (
                    KeySlot::Primary,
                    FabricKey::from_secret(&psk.primary).key_id()
                ),
                (
                    KeySlot::Accept,
                    FabricKey::from_secret(psk.accept.as_ref().unwrap()).key_id()
                ),
            ]
        );
        let loopback = FabricKeyring::for_config(None);
        assert!(!loopback.has_accept());
        assert_eq!(loopback.primary().key_id(), FabricKey::loopback().key_id());
    }

    #[test]
    fn only_the_unconfigured_keyring_reports_the_public_loopback_key() {
        assert!(FabricKeyring::for_config(None).is_loopback_default());
        let configured =
            crate::fabric::FabricPsk::new(SecretString::from("loopback-check-0123456789abcdefgh"));
        assert!(!FabricKeyring::for_config(Some(&configured)).is_loopback_default());
    }
}
