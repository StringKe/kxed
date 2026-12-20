use crate::mesh::codec::{build_frame_codec, ENVELOPE_MAGIC, FLAG_COMPRESSED, FLAG_ENCRYPTED};
use crate::mesh::config::{
    MeshConfig, MeshPeerConfig, DEFAULT_MAX_FRAME_BYTES, MAX_PEER_CONNECTIONS,
};
use crate::mesh::error::MeshError;
use crate::mesh::guard::IpAllowlist;
use crate::mesh::protocol::{encode_frame, MeshFrame};
use crate::mesh::registry::MeshRegistry;
use crate::mesh::replay::ReplayWindow;
use crate::mesh::session::{PeerSession, SessionShared};
use crate::mesh::transport::build_tls_client_config;
use crate::mesh::types::MeshDirection;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use kxed_core::{ConfigSection, SecretString};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::io::Write;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const PSK_A: &str = "0123456789abcdef0123456789abcdef";
const PSK_B: &str = "fedcba9876543210fedcba9876543210";

#[test]
fn replay_window_rejects_duplicate_and_expires_after_ttl() {
    let window = ReplayWindow::with_limits(Duration::from_secs(125), 4);
    let t0 = Instant::now();
    let nonce = [7u8; 16];

    assert!(window.accepts_at("orders", nonce, t0));
    assert!(!window.accepts_at("orders", nonce, t0 + Duration::from_secs(10)));
    assert!(!window.accepts_at("orders", nonce, t0 + Duration::from_secs(120)));
    assert!(window.accepts_at("billing", nonce, t0 + Duration::from_secs(10)));
    assert!(window.accepts_at("orders", nonce, t0 + Duration::from_secs(126)));
}

#[test]
fn replay_window_evicts_oldest_when_capacity_reached() {
    let window = ReplayWindow::with_limits(Duration::from_secs(60), 2);
    let t0 = Instant::now();
    assert!(window.accepts_at("svc", [1u8; 16], t0));
    assert!(window.accepts_at("svc", [2u8; 16], t0));
    assert!(window.accepts_at("svc", [3u8; 16], t0));
    assert!(window.accepts_at("svc", [1u8; 16], t0));
    assert!(!window.accepts_at("svc", [3u8; 16], t0));
}

#[test]
fn adaptive_compression_round_trips_and_blocks_decompression_bomb() {
    let psk = SecretString::from(PSK_A.to_owned());
    let (mut enc, mut dec) = build_frame_codec(
        DEFAULT_MAX_FRAME_BYTES,
        256,
        false,
        &psk,
        &psk,
        MeshDirection::Outbound,
        &[1u8; 16],
        &[2u8; 16],
    );

    // 小帧不压缩，保持裸 postcard 兼容
    let small = MeshFrame::Ping { seq: 42 };
    let small_wire = enc.encode(&small).expect("encode small");
    assert_ne!(small_wire[0], ENVELOPE_MAGIC);
    assert_eq!(dec.decode(&small_wire).expect("decode small"), small);

    // 可压缩大帧自动启用压缩封套
    let large = MeshFrame::StreamItem {
        id: 7,
        data: vec![b'A'; 4096],
    };
    let large_wire = enc.encode(&large).expect("encode large");
    assert_eq!(large_wire[0], ENVELOPE_MAGIC);
    assert_eq!(large_wire[1], FLAG_COMPRESSED);
    assert!(large_wire.len() < 512);
    assert_eq!(dec.decode(&large_wire).expect("decode large"), large);

    // 构造解压后超出 max_frame_bytes 的压缩炸弹，必须以 FrameTooLarge 拒绝
    let mut bomb_encoder = DeflateEncoder::new(Vec::new(), Compression::best());
    bomb_encoder
        .write_all(&vec![0u8; DEFAULT_MAX_FRAME_BYTES + 4096])
        .expect("write bomb");
    let bomb_compressed = bomb_encoder.finish().expect("finish bomb");
    let mut bomb_wire = vec![ENVELOPE_MAGIC, FLAG_COMPRESSED];
    bomb_wire.extend_from_slice(&bomb_compressed);
    assert!(matches!(
        dec.decode(&bomb_wire),
        Err(MeshError::FrameTooLarge { .. })
    ));
}

#[test]
fn e2e_codec_round_trips_bidirectional_and_rejects_plaintext_or_tamper() {
    let psk = SecretString::from(PSK_A.to_owned());
    let client_nonce = [11u8; 16];
    let server_nonce = [22u8; 16];

    let (mut c_enc, mut c_dec) = build_frame_codec(
        DEFAULT_MAX_FRAME_BYTES,
        256,
        true,
        &psk,
        &psk,
        MeshDirection::Outbound,
        &client_nonce,
        &server_nonce,
    );
    let (mut s_enc, mut s_dec) = build_frame_codec(
        DEFAULT_MAX_FRAME_BYTES,
        256,
        true,
        &psk,
        &psk,
        MeshDirection::Inbound,
        &server_nonce,
        &client_nonce,
    );

    let msg = MeshFrame::Call {
        id: 1,
        method: "billing.charge".to_owned(),
        payload: vec![b'x'; 2048],
        deadline_ms: 5000,
        meta: vec![],
    };
    let wire = c_enc.encode(&msg).expect("client e2e encode");
    assert_eq!(wire[0], ENVELOPE_MAGIC);
    assert_eq!(wire[1], FLAG_COMPRESSED | FLAG_ENCRYPTED);
    assert_eq!(s_dec.decode(&wire).expect("server e2e decode"), msg);

    // 跨方向反射攻击必须失败（c2s 密文不能被 client 侧 s2c 解密器接受）
    assert!(matches!(
        c_dec.decode(&wire),
        Err(MeshError::Protocol { .. })
    ));

    // 明文帧混入开启 E2E 的连接必须 fail-closed 拒绝
    let plain_wire =
        encode_frame(&MeshFrame::Ping { seq: 1 }, DEFAULT_MAX_FRAME_BYTES).expect("plain");
    assert!(matches!(
        s_dec.decode(&plain_wire),
        Err(MeshError::Protocol { .. })
    ));

    // 反向回复密文正常往返
    let reply = MeshFrame::Reply {
        id: 1,
        result: Ok(b"charged".to_vec()),
    };
    let reply_wire = s_enc.encode(&reply).expect("server e2e encode");
    assert_eq!(c_dec.decode(&reply_wire).expect("client e2e decode"), reply);

    // 篡改密文字节必须验签失败
    let mut tampered = s_enc
        .encode(&MeshFrame::Ping { seq: 9 })
        .expect("encode ping");
    let last = tampered.len() - 1;
    tampered[last] ^= 0xFF;
    assert!(matches!(
        c_dec.decode(&tampered),
        Err(MeshError::Protocol { .. })
    ));
}

#[test]
fn e2e_codec_preserves_counter_on_oversized_frame_and_supports_psk_rotation() {
    let key_client = SecretString::from(PSK_A.to_owned());
    let key_server = SecretString::from(PSK_B.to_owned());
    let client_nonce = [33u8; 16];
    let server_nonce = [44u8; 16];

    // 双密钥轮转期：client 持 K1 验 K2，server 持 K2 验 K1，按方向归一后派生一致密钥
    let (mut c_enc, mut c_dec) = build_frame_codec(
        1024,
        0,
        true,
        &key_client,
        &key_server,
        MeshDirection::Outbound,
        &client_nonce,
        &server_nonce,
    );
    let (mut s_enc, mut s_dec) = build_frame_codec(
        1024,
        0,
        true,
        &key_server,
        &key_client,
        MeshDirection::Inbound,
        &server_nonce,
        &client_nonce,
    );

    // 超限帧必须在递增 counter 前返回 FrameTooLarge，不破坏后续正常帧
    let oversized = MeshFrame::StreamItem {
        id: 1,
        data: vec![0x55; 1024],
    };
    assert!(matches!(
        c_enc.encode(&oversized),
        Err(MeshError::FrameTooLarge { .. })
    ));

    let ok_frame = MeshFrame::Ping { seq: 7 };
    let wire = c_enc.encode(&ok_frame).expect("encode after oversized");
    assert_eq!(s_dec.decode(&wire).expect("decode rotated c2s"), ok_frame);

    let pong = MeshFrame::Pong { seq: 7 };
    let pong_wire = s_enc.encode(&pong).expect("encode rotated s2c");
    assert_eq!(c_dec.decode(&pong_wire).expect("decode rotated s2c"), pong);
}

#[test]
fn wan_config_validation_enforces_tls_ips_timeouts_and_connections() {
    let mut cfg = MeshConfig {
        enabled: true,
        psk: Some(SecretString::from(PSK_A.to_owned())),
        require_tls: true,
        ..MeshConfig::default()
    };
    cfg.peers.insert(
        "billing".to_owned(),
        MeshPeerConfig::new(vec!["ws://billing.example.com/_mesh/v1".to_owned()]),
    );
    assert!(cfg.validate().is_err(), "require_tls must reject ws://");

    cfg.peers.insert(
        "billing".to_owned(),
        MeshPeerConfig::new(vec!["wss://billing.example.com/_mesh/v1".to_owned()])
            .with_connections(MAX_PEER_CONNECTIONS + 1),
    );
    assert!(cfg.validate().is_err(), "connections > 16 must fail");

    cfg.peers.insert(
        "billing".to_owned(),
        MeshPeerConfig::new(vec!["wss://billing.example.com/_mesh/v1".to_owned()])
            .with_connections(2),
    );
    cfg.allow_ips = vec!["not-an-ip".to_owned()];
    assert!(cfg.validate().is_err(), "invalid CIDR must fail");

    cfg.allow_ips = vec!["10.0.0.0/8".to_owned(), "::1".to_owned()];
    cfg.tls_ca_pem = Some("invalid pem".to_owned());
    assert!(cfg.validate().is_err(), "invalid tls_ca_pem must fail");

    cfg.tls_ca_pem = None;
    cfg.handshake_timeout = Duration::ZERO;
    assert!(cfg.validate().is_err(), "zero handshake_timeout must fail");

    cfg.handshake_timeout = Duration::from_secs(5);
    cfg.max_connections = 0;
    assert!(cfg.validate().is_err(), "zero max_connections must fail");

    cfg.max_connections = 64;
    assert!(cfg.validate().is_ok());

    let allowlist = IpAllowlist::parse(&cfg.allow_ips).expect("parse allow_ips");
    assert!(allowlist.allows("10.1.2.3".parse::<IpAddr>().unwrap()));
    assert!(allowlist.allows("::1".parse::<IpAddr>().unwrap()));
    assert!(!allowlist.allows("192.168.1.1".parse::<IpAddr>().unwrap()));
}

#[test]
fn tls_client_config_builds_default_and_rejects_bad_pem() {
    assert!(build_tls_client_config(None).is_ok());
    assert!(matches!(
        build_tls_client_config(Some("not-a-cert")),
        Err(MeshError::Config { .. })
    ));
}

fn make_test_session(
    registry: &MeshRegistry,
    id: u64,
    slug: &str,
    inst: &str,
    in_flight: usize,
    rtt_us: u64,
    draining: bool,
) -> PeerSession {
    let (tx, _rx) = mpsc::channel(4);
    PeerSession {
        shared: Arc::new(SessionShared {
            session_id: id,
            peer_slug: slug.to_owned(),
            instance_id: inst.to_owned(),
            boot_id: [id as u8; 16],
            dial_slot: Some(id as u32),
            conn_epoch: 1,
            direction: MeshDirection::Outbound,
            max_frame_bytes: DEFAULT_MAX_FRAME_BYTES,
            max_in_flight: 64,
            stream_initial_credits: 8,
            next_stream_id: AtomicU64::new(1),
            peer_draining: AtomicBool::new(draining),
            peer_drain_notify: None,
            in_flight: AtomicUsize::new(in_flight),
            ewma_rtt_us: AtomicU64::new(rtt_us),
            pending_ping: Mutex::new(None),
            probe_waiters: Mutex::new(HashMap::new()),
            frame_tx: tx,
            pending_calls: Mutex::new(HashMap::new()),
            pending_acks: Mutex::new(HashMap::new()),
            streams: Mutex::new(HashMap::new()),
            inbound_tasks: Mutex::new(HashMap::new()),
            closed: CancellationToken::new(),
            global_in_flight: registry.global_in_flight(),
            drain_notify: registry.drain_notify(),
        }),
    }
}

#[test]
fn ip_allowlist_supports_ipv4_ipv6_and_ipv4_mapped_ipv6() {
    let list = IpAllowlist::parse(&[
        "10.61.0.0/16".to_owned(),
        "fd00::/8".to_owned(),
        "2001:db8::1/128".to_owned(),
    ])
    .expect("parse mixed allowlist");

    assert!(list.allows("10.61.5.21".parse::<IpAddr>().unwrap()));
    assert!(list.allows("::ffff:10.61.5.21".parse::<IpAddr>().unwrap()));
    assert!(!list.allows("10.62.5.21".parse::<IpAddr>().unwrap()));
    assert!(!list.allows("::ffff:10.62.5.21".parse::<IpAddr>().unwrap()));

    assert!(list.allows("fd00::abcd".parse::<IpAddr>().unwrap()));
    assert!(list.allows("2001:db8::1".parse::<IpAddr>().unwrap()));
    assert!(!list.allows("2001:db8::2".parse::<IpAddr>().unwrap()));

    let mapped_single =
        IpAllowlist::parse(&["::ffff:10.61.5.21".to_owned()]).expect("parse mapped ipv6");
    assert!(mapped_single.allows("10.61.5.21".parse::<IpAddr>().unwrap()));
    assert!(mapped_single.allows("::ffff:10.61.5.21".parse::<IpAddr>().unwrap()));
    assert!(!mapped_single.allows("10.61.5.22".parse::<IpAddr>().unwrap()));

    let empty = IpAllowlist::parse(&[]).expect("empty allowlist");
    assert!(empty.is_empty());
    assert!(empty.allows("::ffff:10.61.5.21".parse::<IpAddr>().unwrap()));
    assert!(empty.allows("2001:db8::99".parse::<IpAddr>().unwrap()));

    assert!(IpAllowlist::parse(&["   ".to_owned()]).is_err());
    assert!(IpAllowlist::parse(&["10.61.5.21/33".to_owned()]).is_err());
}

#[test]
fn registry_select_prefers_lower_in_flight_then_lower_ewma_rtt() {
    let registry = MeshRegistry::new();

    registry.register(make_test_session(
        &registry,
        1,
        "billing",
        "slow-region",
        0,
        180_000,
        false,
    ));
    registry.register(make_test_session(
        &registry,
        2,
        "billing",
        "fast-region",
        0,
        12_000,
        false,
    ));
    for _ in 0..4 {
        let picked = registry.select("billing", None).expect("select peer");
        assert_eq!(picked.instance_id(), "fast-region");
    }

    // 当 fast-region 有在途请求而 slow-region 空闲时，优先低在途
    registry.register(make_test_session(
        &registry,
        2,
        "billing",
        "fast-region",
        3,
        12_000,
        false,
    ));
    let picked = registry.select("billing", None).expect("select peer");
    assert_eq!(picked.instance_id(), "slow-region");

    let info = registry.peers();
    let slow = info
        .iter()
        .find(|p| p.instance_id == "slow-region")
        .unwrap();
    assert_eq!(slow.rtt_ms, Some(180));
}

#[test]
fn registry_healthy_instances_of_dedupes_selects_best_and_tracks_draining() {
    let registry = MeshRegistry::new();

    // 1. 空注册表返回 PeerOffline。
    assert!(matches!(
        registry.healthy_instances_of("oracle"),
        Err(MeshError::PeerOffline { ref peer }) if peer == "oracle"
    ));

    // 2. 全部实例处于排水状态返回 PeerDraining。
    registry.register(make_test_session(
        &registry, 1, "oracle", "inst-b", 0, 5_000, true,
    ));
    registry.register(make_test_session(
        &registry, 2, "oracle", "inst-b", 0, 2_000, true,
    ));
    assert!(matches!(
        registry.healthy_instances_of("oracle"),
        Err(MeshError::PeerDraining { ref peer }) if peer == "oracle"
    ));

    // 3. 部分排水 + 同实例多连接：
    // - inst-a: 1 健康 + 1 排水 -> 选健康，不计入 skipped_draining
    // - inst-b: 2 排水 -> 计入 skipped_draining = 1
    // - inst-c: 4 健康 -> 按 (in_flight, ewma_rtt_us, session_id) 选 id=32
    registry.register(make_test_session(
        &registry, 10, "oracle", "inst-a", 1, 20_000, false,
    ));
    registry.register(make_test_session(
        &registry, 11, "oracle", "inst-a", 0, 1_000, true,
    ));
    registry.register(make_test_session(
        &registry, 30, "oracle", "inst-c", 2, 5_000, false,
    ));
    registry.register(make_test_session(
        &registry, 31, "oracle", "inst-c", 0, 50_000, false,
    ));
    registry.register(make_test_session(
        &registry, 33, "oracle", "inst-c", 0, 10_000, false,
    ));
    registry.register(make_test_session(
        &registry, 32, "oracle", "inst-c", 0, 10_000, false,
    ));

    let healthy = registry
        .healthy_instances_of("oracle")
        .expect("healthy instances");
    assert_eq!(healthy.skipped_draining, 1);
    assert_eq!(healthy.sessions.len(), 2);
    assert_eq!(healthy.sessions[0].instance_id(), "inst-a");
    assert_eq!(healthy.sessions[0].session_id(), 10);
    assert_eq!(healthy.sessions[1].instance_id(), "inst-c");
    assert_eq!(healthy.sessions[1].session_id(), 32);

    // 4. instances() 聚合视图校验。
    let instances = registry.instances();
    assert_eq!(instances.len(), 3);
    assert_eq!(instances[0].instance_id, "inst-a");
    assert_eq!(instances[0].connections, 2);
    assert_eq!(instances[0].healthy_connections, 1);
    assert!(!instances[0].draining);
    assert_eq!(instances[0].min_rtt_ms, Some(1));

    assert_eq!(instances[1].instance_id, "inst-b");
    assert_eq!(instances[1].connections, 2);
    assert_eq!(instances[1].healthy_connections, 0);
    assert!(instances[1].draining);

    assert_eq!(instances[2].instance_id, "inst-c");
    assert_eq!(instances[2].connections, 4);
    assert_eq!(instances[2].healthy_connections, 4);
    assert!(!instances[2].draining);
    assert_eq!(instances[2].in_flight, 2);
    assert_eq!(instances[2].min_rtt_ms, Some(5));

    // 5. 入站连接并发配额守卫计数与归还校验。
    assert_eq!(registry.inbound_connections(), 0);
    let g1 = registry.try_acquire_inbound(2).expect("slot 1");
    let g2 = registry.try_acquire_inbound(2).expect("slot 2");
    assert_eq!(registry.inbound_connections(), 2);
    assert!(registry.try_acquire_inbound(2).is_none());
    drop(g1);
    assert_eq!(registry.inbound_connections(), 1);
    let _g3 = registry.try_acquire_inbound(2).expect("slot 3");
    assert_eq!(registry.inbound_connections(), 2);
    drop(g2);
    assert_eq!(registry.inbound_connections(), 1);
}
