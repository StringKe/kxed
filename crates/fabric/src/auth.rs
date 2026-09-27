use kxed_core::ExposeSecret;
use kxed_core::SecretString;
use std::net::{SocketAddr, SocketAddrV6};

const AUTH_CONTEXT: &str = "kxed-fabric-psk-v1";
pub const MAC_LEN: usize = 16;
pub const NONCE_LEN: usize = 16;

/// 握手方向。两侧的 MAC 用不同 domain separation 前缀，纯中继方无法把一侧
/// 收到的应答当作另一侧的应答转发。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandshakeRole {
    Initiator,
    Responder,
}

impl HandshakeRole {
    pub fn domain(self) -> &'static [u8] {
        match self {
            Self::Initiator => b"kxed-fabric-psk-initiator-v1",
            Self::Responder => b"kxed-fabric-psk-responder-v1",
        }
    }

    pub fn peer(self) -> Self {
        match self {
            Self::Initiator => Self::Responder,
            Self::Responder => Self::Initiator,
        }
    }
}

/// 握手 transcript 的连接绑定。中继方与被中继方看到的 TCP 两端地址不同，
/// 因此一条连接上的 MAC 搬到另一条连接上验不过。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HandshakeBinding {
    pub initiator: SocketAddr,
    pub responder: SocketAddr,
}

impl HandshakeBinding {
    /// 从本端视角构造：`role` 是本端角色，两个地址取自同一条 TcpStream。
    pub fn from_stream(role: HandshakeRole, local: SocketAddr, peer: SocketAddr) -> Self {
        let (local, peer) = (canonical_addr(local), canonical_addr(peer));
        match role {
            HandshakeRole::Initiator => Self {
                initiator: local,
                responder: peer,
            },
            HandshakeRole::Responder => Self {
                initiator: peer,
                responder: local,
            },
        }
    }

    pub fn write_into(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(self.initiator.to_string().as_bytes());
        out.push(0);
        out.extend_from_slice(self.responder.to_string().as_bytes());
        out.push(0);
    }
}

/// 双栈监听时同一条连接的两端可能一侧看到 IPv4、另一侧看到 v4-mapped IPv6；
/// scope_id 是各自主机的网卡索引、flowinfo 也只在本端有意义，都不能进入共享 transcript。
fn canonical_addr(addr: SocketAddr) -> SocketAddr {
    match addr {
        SocketAddr::V6(v6) => match v6.ip().to_ipv4_mapped() {
            Some(v4) => SocketAddr::new(std::net::IpAddr::V4(v4), v6.port()),
            None => SocketAddr::V6(SocketAddrV6::new(*v6.ip(), v6.port(), 0, 0)),
        },
        SocketAddr::V4(_) => addr,
    }
}

#[derive(Clone)]
pub struct AuthKey {
    key: [u8; 32],
}

impl AuthKey {
    pub fn from_secret(secret: &SecretString) -> Self {
        let key = blake3::derive_key(AUTH_CONTEXT, secret.expose_secret().as_bytes());
        Self { key }
    }

    pub fn compute_mac(&self, data: &[u8]) -> [u8; MAC_LEN] {
        let hash = blake3::keyed_hash(&self.key, data);
        let mut mac = [0u8; MAC_LEN];
        mac.copy_from_slice(&hash.as_bytes()[..MAC_LEN]);
        mac
    }

    pub fn verify_mac(&self, data: &[u8], expected: &[u8; MAC_LEN]) -> bool {
        let actual = self.compute_mac(data);
        constant_time_eq(&actual, expected)
    }
}

fn constant_time_eq(a: &[u8; MAC_LEN], b: &[u8; MAC_LEN]) -> bool {
    let mut diff = 0u8;
    for i in 0..MAC_LEN {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

/// 抗重放依赖 nonce 不可预测，所以只用系统 CSPRNG；熵源不可用时直接 panic，
/// 降级到时钟或 pid 派生等于把 PSK 握手降成可预测质询。
pub fn generate_nonce() -> [u8; NONCE_LEN] {
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce).expect("system CSPRNG for the Fabric handshake nonce");
    nonce
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_deterministic_keys() {
        let secret = SecretString::from("test-password-1234");
        let key1 = AuthKey::from_secret(&secret);
        let key2 = AuthKey::from_secret(&secret);
        assert_eq!(key1.key, key2.key);
    }

    #[test]
    fn verifies_matching_mac() {
        let secret = SecretString::from("secret-key");
        let auth = AuthKey::from_secret(&secret);
        let data = b"fabric-handshake-payload";
        let mac = auth.compute_mac(data);
        assert!(auth.verify_mac(data, &mac));
    }

    #[test]
    fn rejects_mismatched_mac_or_data() {
        let secret = SecretString::from("secret-key");
        let auth = AuthKey::from_secret(&secret);
        let data = b"fabric-handshake-payload";
        let mac = auth.compute_mac(data);
        assert!(!auth.verify_mac(b"other-payload", &mac));

        let other_auth = AuthKey::from_secret(&SecretString::from("other-secret"));
        assert!(!other_auth.verify_mac(data, &mac));
    }

    #[test]
    fn binding_is_identical_on_both_ends_of_one_connection() {
        let initiator: SocketAddr = "10.0.0.1:40000".parse().unwrap();
        let responder: SocketAddr = "10.0.0.2:7900".parse().unwrap();
        assert_eq!(
            HandshakeBinding::from_stream(HandshakeRole::Initiator, initiator, responder),
            HandshakeBinding::from_stream(HandshakeRole::Responder, responder, initiator)
        );
    }

    #[test]
    fn v4_mapped_addresses_bind_the_same_as_plain_v4() {
        let mapped: SocketAddr = "[::ffff:10.0.0.2]:7900".parse().unwrap();
        let plain: SocketAddr = "10.0.0.2:7900".parse().unwrap();
        let peer: SocketAddr = "10.0.0.1:40000".parse().unwrap();
        assert_eq!(
            HandshakeBinding::from_stream(HandshakeRole::Responder, mapped, peer),
            HandshakeBinding::from_stream(HandshakeRole::Responder, plain, peer)
        );
    }

    #[test]
    fn link_local_scope_ids_from_different_hosts_bind_the_same_transcript() {
        let at = |text: &str| text.parse::<SocketAddr>().unwrap();
        let initiator_view = HandshakeBinding::from_stream(
            HandshakeRole::Initiator,
            at("[fe80::a%3]:40000"),
            at("[fe80::b%3]:7900"),
        );
        let responder_view = HandshakeBinding::from_stream(
            HandshakeRole::Responder,
            at("[fe80::b%2]:7900"),
            at("[fe80::a%2]:40000"),
        );
        assert_eq!(initiator_view, responder_view);
        let (mut left, mut right) = (Vec::new(), Vec::new());
        initiator_view.write_into(&mut left);
        responder_view.write_into(&mut right);
        assert_eq!(left, right);
    }

    #[test]
    fn each_role_derives_a_different_mac_from_one_transcript() {
        let auth = AuthKey::from_secret(&SecretString::from("role-secret-1234"));
        let mut input = Vec::new();
        input.extend_from_slice(HandshakeRole::Initiator.domain());
        let initiator = auth.compute_mac(&input);
        let mut input = Vec::new();
        input.extend_from_slice(HandshakeRole::Responder.domain());
        assert_ne!(initiator, auth.compute_mac(&input));
    }
}
