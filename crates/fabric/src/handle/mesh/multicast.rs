//! 同集群加密 UDP 组播信标：本机多进程与二层局域网无需手写 `fabric.seeds`，靠 `cluster_id` 派生的 AEAD 密钥相互认证并交换 `gossip_advertise`。

use crate::auth::{FabricKey, FabricKeyring, KEY_ID_LEN};
use crate::handle::FabricHandle;
use crate::types::NodeId;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305};
use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;
use tokio::net::UdpSocket;

const MAGIC: &[u8; 4] = b"KXMD";
const AAD: &[u8] = b"kxed-fabric-multicast-v1";
const NONCE_LEN: usize = 12;
const HEADER_LEN: usize = 4 + KEY_ID_LEN + NONCE_LEN;
const MAX_DATAGRAM: usize = 256;
const STEADY_BEACON_INTERVAL: Duration = Duration::from_secs(5);

struct BeaconKeys {
    primary_id: [u8; KEY_ID_LEN],
    primary: LessSafeKey,
    accept: Option<([u8; KEY_ID_LEN], LessSafeKey)>,
}

impl BeaconKeys {
    fn new(keyring: &FabricKeyring, cluster_id: &str) -> Self {
        let make = |key: &FabricKey| {
            let material = key.gossip_key(cluster_id);
            let unbound = UnboundKey::new(&CHACHA20_POLY1305, &material).expect("32-byte key");
            (key.key_id(), LessSafeKey::new(unbound))
        };
        let mut candidates = keyring.candidates().map(|(_, key)| make(key));
        let (primary_id, primary) = candidates.next().expect("primary fabric key");
        let accept = candidates.next();
        Self {
            primary_id,
            primary,
            accept,
        }
    }

    fn seal(&self, node: NodeId, gossip_addr: SocketAddr) -> Option<Vec<u8>> {
        let mut nonce_bytes = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce_bytes).ok()?;
        let addr_text = gossip_addr.to_string();
        let mut body = Vec::with_capacity(16 + addr_text.len() + 16);
        body.extend_from_slice(&node.0.to_be_bytes());
        body.extend_from_slice(addr_text.as_bytes());
        self.primary
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce_bytes),
                Aad::from(AAD),
                &mut body,
            )
            .ok()?;
        let mut packet = Vec::with_capacity(HEADER_LEN + body.len());
        packet.extend_from_slice(MAGIC);
        packet.extend_from_slice(&self.primary_id);
        packet.extend_from_slice(&nonce_bytes);
        packet.extend_from_slice(&body);
        Some(packet)
    }

    fn open(&self, datagram: &[u8]) -> Option<(NodeId, SocketAddr)> {
        if datagram.len() <= HEADER_LEN + 16 || &datagram[..4] != MAGIC {
            return None;
        }
        let key_id = &datagram[4..4 + KEY_ID_LEN];
        let key = if constant_time_eq::constant_time_eq(key_id, &self.primary_id) {
            &self.primary
        } else if let Some((accept_id, accept)) = &self.accept {
            if constant_time_eq::constant_time_eq(key_id, accept_id) {
                accept
            } else {
                return None;
            }
        } else {
            return None;
        };
        let mut nonce = [0u8; NONCE_LEN];
        nonce.copy_from_slice(&datagram[4 + KEY_ID_LEN..HEADER_LEN]);
        let mut buf = datagram[HEADER_LEN..].to_vec();
        let plain = key
            .open_in_place(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(AAD),
                &mut buf,
            )
            .ok()?;
        if plain.len() <= 16 {
            return None;
        }
        let mut id_bytes = [0u8; 16];
        id_bytes.copy_from_slice(&plain[..16]);
        let addr = std::str::from_utf8(&plain[16..])
            .ok()?
            .parse::<SocketAddr>()
            .ok()?;
        Some((NodeId(u128::from_be_bytes(id_bytes)), addr))
    }
}

pub(in crate::handle) fn bind_multicast_socket(
    multicast_addr: SocketAddr,
    gossip_advertise: SocketAddr,
) -> io::Result<UdpSocket> {
    let domain = if multicast_addr.is_ipv6() {
        Domain::IPV6
    } else {
        Domain::IPV4
    };
    let socket = Socket::new(domain, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    #[cfg(unix)]
    socket.set_reuse_port(true)?;
    socket.set_nonblocking(true)?;
    match multicast_addr {
        SocketAddr::V4(group) => {
            let iface = match gossip_advertise.ip() {
                IpAddr::V4(v4) if v4.is_loopback() => Ipv4Addr::LOCALHOST,
                IpAddr::V4(v4) => v4,
                IpAddr::V6(_) => Ipv4Addr::UNSPECIFIED,
            };
            socket.bind(&SockAddr::from(SocketAddr::new(
                IpAddr::V4(Ipv4Addr::UNSPECIFIED),
                group.port(),
            )))?;
            socket.join_multicast_v4(group.ip(), &iface)?;
            socket.set_multicast_loop_v4(true)?;
            socket.set_multicast_ttl_v4(1)?;
            socket.set_multicast_if_v4(&iface)?;
        }
        SocketAddr::V6(group) => {
            socket.set_only_v6(true)?;
            socket.bind(&SockAddr::from(SocketAddr::new(
                IpAddr::V6(Ipv6Addr::UNSPECIFIED),
                group.port(),
            )))?;
            socket.join_multicast_v6(group.ip(), 0)?;
            socket.set_multicast_loop_v6(true)?;
        }
    }
    UdpSocket::from_std(socket.into())
}

pub(in crate::handle) async fn multicast_discovery_loop(
    handle: FabricHandle,
    socket: UdpSocket,
    multicast_addr: SocketAddr,
    bootstrap_interval: Duration,
) {
    let keys = BeaconKeys::new(&handle.inner.fabric_keys, &handle.inner.cluster_id);
    let Some(local_gossip) = handle.gossip_advertise() else {
        return;
    };
    let mut tick = tokio::time::interval(bootstrap_interval);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_sent = None::<tokio::time::Instant>;
    let mut buf = [0u8; MAX_DATAGRAM];
    loop {
        tokio::select! {
            _ = handle.inner.close_notify.notified() => return,
            received = socket.recv_from(&mut buf) => {
                let Ok((len, _)) = received else {
                    continue;
                };
                if let Some((peer_id, peer_addr)) = keys.open(&buf[..len]) {
                    if peer_id != handle.local_id() {
                        handle.discover_peers([peer_addr]).await;
                    }
                }
            }
            _ = tick.tick() => {
                let live_peers = handle.inner.members.load().len();
                let formed = live_peers + 1 >= handle.inner.placement_quorum;
                let due = match last_sent {
                    None => true,
                    Some(at) if !formed => at.elapsed() >= bootstrap_interval,
                    Some(at) => at.elapsed() >= STEADY_BEACON_INTERVAL,
                };
                if !due {
                    continue;
                }
                last_sent = Some(tokio::time::Instant::now());
                if let Some(packet) = keys.seal(handle.local_id(), local_gossip) {
                    let _ = socket.send_to(&packet, multicast_addr).await;
                }
            }
        }
    }
}
