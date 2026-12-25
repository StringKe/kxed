use super::replay::ReplayWindow;
use super::seal::{GossipSealer, HEADER_LEN, OVERHEAD};
use super::sealed::{MAX_DATAGRAM, SealedSocket};
use super::{GossipAuthCounters, GossipKeys, GossipTransport};
use crate::fabric::FabricPsk;
use crate::fabric::auth::FabricKeyring;
use chitchat::transport::{ChannelTransport, RecvOutcome, SendOutcome, Socket, Transport};
use chitchat::{
    ChitchatConfig, ChitchatEnvelope, ChitchatHandle, ChitchatId, ChitchatMessage,
    FailureDetectorConfig, MAX_DECOMPRESSED_BYTES, MAX_UDP_DATAGRAM_PAYLOAD_SIZE, ProtocolVersion,
    spawn_chitchat,
};
use kxed_core::SecretString;
use kxed_core::testing::EVENT_LIMIT;
use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const ALPHA: &str = "gossip-secret-alpha-0123456789abcdef";
const BETA: &str = "gossip-secret-beta-0123456789abcdefg";
const CLUSTER: &str = "kxed-sealed-test";
const DROP_WINDOW: Duration = Duration::from_millis(200);

fn keys(secret: &str) -> GossipKeys {
    let psk = FabricPsk::new(SecretString::from(secret));
    GossipKeys::new(&FabricKeyring::for_config(Some(&psk)), CLUSTER)
}

fn transport(secret: &str) -> GossipTransport {
    GossipTransport {
        keys: keys(secret),
        counters: Arc::new(GossipAuthCounters::default()),
        retention: Duration::from_secs(3600),
    }
}

fn loopback() -> SocketAddr {
    ([127, 0, 0, 1], 0).into()
}

fn bad_envelope() -> ChitchatEnvelope {
    ChitchatEnvelope {
        version: ProtocolVersion::V0,
        message: ChitchatMessage::BadCluster,
    }
}

async fn open_sealed(keys: GossipKeys) -> SealedSocket {
    SealedSocket::open(
        loopback(),
        GossipSealer::new(keys),
        ReplayWindow::new(Duration::from_secs(3600)),
        Arc::new(GossipAuthCounters::default()),
    )
    .await
    .unwrap()
}

fn seal_raw(secret: &str, salt: [u8; 16], counter: u64, plain: &[u8]) -> Vec<u8> {
    let mut buf = vec![0u8; plain.len() + OVERHEAD];
    buf[HEADER_LEN..HEADER_LEN + plain.len()].copy_from_slice(plain);
    let len = GossipSealer::resume(keys(secret), salt, counter).seal(&mut buf, plain.len());
    buf.truncate(len);
    buf
}

async fn spawn_peer(
    id: &str,
    listen: SocketAddr,
    seeds: &[SocketAddr],
    net: &dyn Transport,
) -> ChitchatHandle {
    let cfg = ChitchatConfig {
        chitchat_id: ChitchatId::new(id.to_owned(), 1, listen),
        cluster_id: CLUSTER.to_owned(),
        extra_cluster_ids: HashSet::new(),
        gossip_interval: Duration::from_millis(50),
        listen_addr: listen,
        seed_nodes: seeds.iter().map(ToString::to_string).collect(),
        failure_detector_config: FailureDetectorConfig {
            phi_threshold: 8.0,
            initial_interval: Duration::from_millis(50),
            ..FailureDetectorConfig::default()
        },
        marked_for_deletion_grace_period: Duration::from_secs(60),
        catchup_callback: None,
        extra_liveness_predicate: None,
        protocol_version: ProtocolVersion::V0,
    };
    spawn_chitchat(cfg, Vec::new(), net).await.unwrap()
}

fn pseudo_ascii(seed: u64, len: usize) -> String {
    let mut s = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0xd1b5_4a32_d192_ed03;
    (0..len)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            char::from(b'!' + (s as u8 % 90))
        })
        .collect()
}

async fn free_udp_addr() -> SocketAddr {
    tokio::net::UdpSocket::bind(loopback())
        .await
        .unwrap()
        .local_addr()
        .unwrap()
}

/// 全字段解构静态证明 `SealedSocket` 只持有单个外网 `wire` UDP 套接字；
/// 双节点凭相同 PSK 完成握手同步，错钥、篡改密文与截断报文全部静默丢弃。
#[tokio::test]
async fn sealed_socket_binds_single_udp_socket_syncs_peers_and_drops_corrupt_packets() {
    let raw_sealed = open_sealed(keys(ALPHA)).await;
    let SealedSocket {
        wire,
        sealer: _,
        replay: _,
        counters: _,
        plain,
        buf,
    } = &raw_sealed;
    assert_ne!(wire.local_addr().unwrap().port(), 0);
    assert_eq!((plain.len(), buf.len()), (0, MAX_DATAGRAM));
    drop(raw_sealed);

    let (addr1, addr2) = (free_udp_addr().await, free_udp_addr().await);
    let net = transport(ALPHA);
    let node1 = spawn_peer("node-alpha", addr1, &[], &net).await;
    let id1 = node1.chitchat_id().clone();
    let node2 = spawn_peer("node-beta", addr2, &[addr1], &net).await;
    let id2 = node2.chitchat_id().clone();
    node2
        .with_chitchat(|c| c.self_node_state().set("role", "joiner"))
        .await;

    let attacker = tokio::net::UdpSocket::bind(loopback()).await.unwrap();
    let valid_wire = seal_raw(ALPHA, [1; 16], 0, &bad_envelope().serialize_to_vec());
    let last = valid_wire.len() - 1;
    for len in [0, 1, HEADER_LEN - 1, OVERHEAD - 1, last] {
        attacker.send_to(&valid_wire[..len], addr1).await.unwrap();
    }
    let mut tampered = valid_wire.clone();
    tampered[HEADER_LEN] ^= 0xff;
    for packet in [
        tampered,
        seal_raw(BETA, [2; 16], 0, b"forged"),
        seal_raw(ALPHA, [3; 16], 0, b"not-a-chitchat-envelope"),
    ] {
        attacker.send_to(&packet, addr1).await.unwrap();
    }

    node1
        .with_chitchat(|chitchat| chitchat.self_node_state().set("after_attack", "ok"))
        .await;
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let on_2 = node2
                .with_chitchat(|c| c.node_state(&id1)?.get("after_attack").map(str::to_owned))
                .await;
            let on_1 = node1
                .with_chitchat(|c| c.node_state(&id2)?.get("role").map(str::to_owned))
                .await;
            if on_2.as_deref() == Some("ok") && on_1.as_deref() == Some("joiner") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("two PSK nodes synchronize gossip state");
    node2.shutdown().await.unwrap();
    node1.shutdown().await.unwrap();
}

fn zstd_zero_frame(mut remaining: usize) -> Vec<u8> {
    let mut frame = Vec::from([0x28, 0xb5, 0x2f, 0xfd, 0xa0]);
    frame.extend_from_slice(&(remaining as u32).to_le_bytes());
    loop {
        let chunk = remaining.min(128 * 1024);
        remaining -= chunk;
        let header = ((chunk as u32) << 3) | (1 << 1) | u32::from(remaining == 0);
        frame.extend_from_slice(&header.to_le_bytes()[..3]);
        frame.push(0x00);
        if remaining == 0 {
            return frame;
        }
    }
}

/// 2 MiB 全零压进数 KB 的单帧与多块 zstd 炸弹经 AEAD 到达 `SealedSocket` 时在解压上限处丢弃，socket 保持健康。
#[tokio::test]
async fn sealed_socket_drops_zstd_decompression_bombs_and_stays_healthy() {
    let wrap_blocks = |chunk: &[u8], count: usize| {
        let mut msg = Vec::from(45_139u16.to_le_bytes());
        msg.extend_from_slice(&[ProtocolVersion::V0.to_code(), 2]);
        for _ in 0..count {
            msg.push(1);
            msg.extend_from_slice(&(chunk.len() as u16).to_le_bytes());
            msg.extend_from_slice(chunk);
        }
        msg.push(0);
        msg
    };
    let single_bomb = wrap_blocks(&zstd_zero_frame(2 * 1024 * 1024), 1);
    let blocks = (2 * 1024 * 1024) / (32 * 1024);
    assert!(blocks * 32 * 1024 > MAX_DECOMPRESSED_BYTES);
    let multi_bomb = wrap_blocks(&zstd_zero_frame(32 * 1024), blocks);

    let mut receiver = transport(ALPHA).open(loopback()).await.unwrap();
    let target = receiver.local_addr().unwrap();
    let raw = tokio::net::UdpSocket::bind(loopback()).await.unwrap();
    for (n, bomb) in [(0, &single_bomb), (1, &multi_bomb)] {
        raw.send_to(&seal_raw(ALPHA, [8; 16], n, bomb), target)
            .await
            .unwrap();
    }
    assert!(
        tokio::time::timeout(DROP_WINDOW, receiver.recv())
            .await
            .is_err()
    );

    let healthy = bad_envelope();
    raw.send_to(
        &seal_raw(ALPHA, [8; 16], 2, &healthy.serialize_to_vec()),
        target,
    )
    .await
    .unwrap();
    let delivered = tokio::time::timeout(EVENT_LIMIT, receiver.recv())
        .await
        .expect("socket stays healthy after dropping zstd bombs")
        .unwrap();
    assert_eq!(delivered.envelope, healthy);
}

/// 驱动真实 `SealedSocket` 的封包与解包检验标准 IPv4 UDP `65_507` 字节上限（跨平台不受 macOS `maxdgram=9216` 限制）。
struct SealedMtuProbe {
    inner: ChannelTransport,
    keys: GossipKeys,
    max_wire: Arc<AtomicUsize>,
}

struct SealedProbeSocket {
    inner: Box<dyn Socket>,
    tx_seal: SealedSocket,
    rx_open: SealedSocket,
    max_wire: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl Transport for SealedMtuProbe {
    async fn open(&self, listen: SocketAddr) -> anyhow::Result<Box<dyn Socket>> {
        Ok(Box::new(SealedProbeSocket {
            inner: self.inner.open(listen).await?,
            tx_seal: open_sealed(self.keys.clone()).await,
            rx_open: open_sealed(self.keys.clone()).await,
            max_wire: self.max_wire.clone(),
        }))
    }
}

#[async_trait::async_trait]
impl Socket for SealedProbeSocket {
    fn local_addr(&self) -> anyhow::Result<SocketAddr> {
        self.inner.local_addr()
    }

    async fn send(&mut self, to: SocketAddr, env: ChitchatEnvelope) -> anyhow::Result<SendOutcome> {
        let len = self.tx_seal.seal_envelope(&env)?;
        assert!(len <= MAX_DATAGRAM);
        self.max_wire.fetch_max(len, Ordering::Relaxed);
        self.rx_open.buf[..len].copy_from_slice(&self.tx_seal.buf[..len]);
        let reopened = self.rx_open.open_datagram(to, len).expect("valid AEAD");
        self.inner.send(to, reopened.envelope).await
    }

    async fn recv(&mut self) -> anyhow::Result<RecvOutcome> {
        self.inner.recv().await
    }
}

/// 满载状态同步时，扣除 60B `OVERHEAD` 使 `SealedSocket` 封包紧贴且永不越过 `65_507` 字节上限。
#[tokio::test]
async fn full_capacity_kv_sync_stays_within_sealed_udp_limit() {
    assert_eq!(MAX_UDP_DATAGRAM_PAYLOAD_SIZE + OVERHEAD, MAX_DATAGRAM);
    let max_wire = Arc::new(AtomicUsize::new(0));
    let probe = SealedMtuProbe {
        inner: ChannelTransport::with_mtu(MAX_UDP_DATAGRAM_PAYLOAD_SIZE),
        keys: keys(ALPHA),
        max_wire: max_wire.clone(),
    };
    let addr1: SocketAddr = "127.0.0.1:18001".parse().unwrap();
    let addr2: SocketAddr = "127.0.0.1:18002".parse().unwrap();
    let node1 = spawn_peer("seed", addr1, &[], &probe).await;
    let id1 = node1.chitchat_id().clone();
    node1
        .with_chitchat(|c| {
            for idx in 0..120u64 {
                c.self_node_state()
                    .set(format!("heavy_{idx:03}"), pseudo_ascii(idx, 1024));
            }
            for idx in 0..249u16 {
                let id = ChitchatId::new(
                    pseudo_ascii(u64::from(idx) + 1_000, 220),
                    u64::from(idx) + 1,
                    ([127, 0, 0, 1], 20_000 + idx).into(),
                );
                let val = chitchat::VersionedValue {
                    value: pseudo_ascii(u64::from(idx) + 5_000, 32),
                    version: 1,
                    status: chitchat::DeletionStatus::Set,
                };
                c.reset_node_state_if_update(&id, [("k".into(), val)].into_iter(), 1, 0);
            }
        })
        .await;
    let node2 = spawn_peer("joiner", addr2, &[addr1], &probe).await;
    tokio::time::timeout(EVENT_LIMIT, async {
        while node2
            .with_chitchat(|c| c.node_state(&id1).map_or(0, |s| s.num_key_values()))
            .await
            < 120
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("full-capacity KV set converges within sealed 65_507B UDP limit");
    let peak = max_wire.load(Ordering::Relaxed);
    assert!((MAX_UDP_DATAGRAM_PAYLOAD_SIZE..=MAX_DATAGRAM).contains(&peak));
    node2.shutdown().await.unwrap();
    node1.shutdown().await.unwrap();
}
