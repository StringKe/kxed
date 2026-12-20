use crate::mesh::codec::build_frame_codec;
use crate::mesh::guard::IpAllowlist;
use crate::mesh::protocol::MeshFrame;
use crate::mesh::replay::ReplayWindow;
use crate::mesh::types::MeshDirection;
use kxed_core::SecretString;
use std::net::IpAddr;
use std::time::{Duration, Instant};

/// INV-22 回归护栏：`IpAllowlist::parse` 将 IPv4-mapped IPv6 CIDR 规范化为 IPv4 CIDR，
/// 使 `::ffff:10.0.0.0/104` 同时放行网段内的 IPv4 与 IPv4-mapped IPv6 地址，并拒绝网段外地址。
#[test]
fn inv22_allowlist_ipv4_mapped_ipv6_cidr_matches_ipv4_and_mapped_ipv6() {
    let cidr_list = IpAllowlist::parse(&["::ffff:10.0.0.0/104".to_owned()]).unwrap();
    let v4: IpAddr = "10.0.0.5".parse().unwrap();
    let v4_mapped: IpAddr = "::ffff:10.0.0.5".parse().unwrap();
    let outside_v4: IpAddr = "11.0.0.5".parse().unwrap();
    let outside_mapped: IpAddr = "::ffff:11.0.0.5".parse().unwrap();

    assert!(cidr_list.allows(v4));
    assert!(cidr_list.allows(v4_mapped));
    assert!(!cidr_list.allows(outside_v4));
    assert!(!cidr_list.allows(outside_mapped));

    let single_cidr = IpAllowlist::parse(&["::ffff:127.0.0.1/128".to_owned()]).unwrap();
    let bare_ip = IpAllowlist::parse(&["::ffff:127.0.0.1".to_owned()]).unwrap();
    let loopback_v4: IpAddr = "127.0.0.1".parse().unwrap();
    let loopback_mapped: IpAddr = "::ffff:127.0.0.1".parse().unwrap();
    assert!(bare_ip.allows(loopback_mapped));
    assert!(
        single_cidr.allows(loopback_v4) && single_cidr.allows(loopback_mapped),
        "回归护栏：单主机 CIDR `::ffff:127.0.0.1/128` 必须同时匹配 IPv4 与 `::ffff:127.0.0.1`"
    );
}

/// INV-23 回归护栏：`ReplayWindow` 按 `app_slug` 分桶隔离，
/// `peer-b` 洪泛 16,384 条 nonce 仅在其自身桶内淘汰，绝不挤出 `peer-a` 未过期的 nonce；
/// 当全局总容量被其他 peer 未过期条目占满时 fail-closed，同样不驱逐其他 peer 未过期记录。
#[test]
fn inv23_replay_window_per_peer_buckets_isolate_unexpired_nonces() {
    let window = ReplayWindow::new();
    let t0 = Instant::now();
    let victim_nonce = [0xAA; 16];

    assert!(window.accepts_at("peer-a", victim_nonce, t0));
    assert!(!window.accepts_at("peer-a", victim_nonce, t0 + Duration::from_secs(1)));

    // peer-b 在 1s 内洪泛 16,384 条不同 nonce，仅在其自身 2,048 桶内 FIFO 淘汰。
    for i in 0..16_384u64 {
        let mut flood = [0u8; 16];
        flood[..8].copy_from_slice(&i.to_le_bytes());
        assert!(
            window.accepts_at("peer-b", flood, t0 + Duration::from_secs(1)),
            "peer-b flood nonce {i} should be accepted in its own bucket"
        );
    }

    // peer-a 未过期 nonce 在 TTL 内仍必须被拒绝，TTL 过期后才可重新接受。
    assert!(
        !window.accepts_at("peer-a", victim_nonce, t0 + Duration::from_secs(2)),
        "peer-b 洪泛不得挤掉 peer-a 未过期 nonce"
    );
    assert!(!window.accepts_at("peer-a", victim_nonce, t0 + Duration::from_secs(120)));
    assert!(window.accepts_at("peer-a", victim_nonce, t0 + Duration::from_secs(126)));

    // 全局总容量占满时，新 peer fail-closed，绝不驱逐已有 peer 未过期 nonce。
    let bounded = ReplayWindow::with_bucket_limits(Duration::from_secs(125), 4, 8);
    for i in 0..4u8 {
        assert!(bounded.accepts_at("peer-a", [i; 16], t0));
        assert!(bounded.accepts_at("peer-b", [0x80 + i; 16], t0));
    }
    assert!(
        !bounded.accepts_at("peer-c", [0xFF; 16], t0 + Duration::from_secs(1)),
        "全局容量被未过期条目占满时，新 peer 必须 fail-closed"
    );
    assert!(!bounded.accepts_at("peer-a", [0; 16], t0 + Duration::from_secs(1)));
    assert!(!bounded.accepts_at("peer-b", [0x80; 16], t0 + Duration::from_secs(1)));
    // 过期后可自动回收并接受新 peer。
    assert!(bounded.accepts_at("peer-c", [0xFF; 16], t0 + Duration::from_secs(126)));
}

/// INV-24 验证：E2E AEAD 解密失败（篡改帧或明文降级帧）不推进接收端 nonce counter，后续合法帧仍可正常解密。
#[test]
fn inv24_bmc_e2e_codec_tamper_does_not_desync_counter() {
    let psk = SecretString::from("0123456789abcdef0123456789abcdef".to_owned());
    let c_nonce = [1u8; 16];
    let s_nonce = [2u8; 16];
    let (mut c_enc, _c_dec) = build_frame_codec(
        64 * 1024,
        1024,
        true,
        &psk,
        &psk,
        MeshDirection::Outbound,
        &c_nonce,
        &s_nonce,
    );
    let (_s_enc, mut s_dec) = build_frame_codec(
        64 * 1024,
        1024,
        true,
        &psk,
        &psk,
        MeshDirection::Inbound,
        &s_nonce,
        &c_nonce,
    );

    let mut frame0 = c_enc.encode(&MeshFrame::Ping { seq: 1 }).unwrap();
    let frame1 = c_enc.encode(&MeshFrame::Ping { seq: 2 }).unwrap();

    // 篡改密文末字节与尝试明文降级均被拒绝，且不得递增接收端 counter。
    let last = frame0.len() - 1;
    frame0[last] ^= 0x01;
    assert!(s_dec.decode(&frame0).is_err());
    assert!(s_dec.decode(&[0x00, 0x01, 0x02]).is_err());

    // 恢复 frame0 后按序解密 frame0 与 frame1，证明 counter 保持同步。
    frame0[last] ^= 0x01;
    assert!(matches!(
        s_dec.decode(&frame0).unwrap(),
        MeshFrame::Ping { seq: 1 }
    ));
    assert!(matches!(
        s_dec.decode(&frame1).unwrap(),
        MeshFrame::Ping { seq: 2 }
    ));
}

#[test]
fn remote_timeout_identity_survives_reply_and_ack_frames() {
    use crate::mesh::error::{MeshError, RemoteError};
    use crate::mesh::protocol::{decode_frame, encode_frame};
    use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};

    for id in [0, 1, 127, 128, u64::MAX] {
        let peer = format!("orders-{id}");
        let method = format!("invoices.fetch_{id}");
        for code in ["mesh_timeout", "mesh_timeout_retry", "batch_timeout"] {
            for status in [408, 500, 504] {
                let remote = RemoteError {
                    code: code.into(),
                    status,
                    message: format!("超时 {id}"),
                    not_executed: false,
                };
                for frame in [
                    MeshFrame::Reply {
                        id,
                        result: Err(remote.clone()),
                    },
                    MeshFrame::Ack {
                        id,
                        err: Some(remote.clone()),
                    },
                ] {
                    let bytes = encode_frame(&frame, 1024).unwrap();
                    let decoded = decode_frame(&bytes, bytes.len()).unwrap();
                    assert_eq!(decoded, frame);
                    let error = match decoded {
                        MeshFrame::Reply { result: Err(e), .. }
                        | MeshFrame::Ack { err: Some(e), .. } => e,
                        _ => unreachable!(),
                    };
                    let mapped = MeshError::from_remote(&peer, &method, error);
                    if code == "mesh_timeout" {
                        assert_eq!(mapped.class(), FailureClass::Indeterminate, "{frame:?}");
                        assert_eq!(
                            mapped,
                            MeshError::Timeout {
                                peer: peer.clone(),
                                method: method.clone()
                            }
                        );
                        let response = AppErr::from(mapped);
                        assert_eq!(response.code(), Some("mesh_timeout"));
                        assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
                    } else {
                        assert_eq!(mapped.class(), FailureClass::Settled);
                        assert_eq!(
                            mapped,
                            MeshError::Remote {
                                code: code.into(),
                                status,
                                message: remote.message.clone()
                            }
                        );
                    }
                }
            }
        }
    }
}
