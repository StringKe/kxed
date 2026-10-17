use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn udp_handler_saturation_drops_and_counts_without_blocking_receive() {
    UDP_HANDLER_RELEASE.store(false, Ordering::Release);
    UDP_HANDLER_HITS.store(0, Ordering::Release);
    let config = crate::ephemeral::config();
    let running = App::new()
        .config(config)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .udp("main", UdpService::new(saturated_udp))
        .start()
        .await
        .expect("start saturated UDP app");
    let client = tokio::net::UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("UDP client");
    let target = running.udp_addr("main").expect("UDP listener");

    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while UDP_HANDLER_HITS.load(Ordering::Acquire) < 256 {
            for _ in 0..64 {
                client.send_to(b"load", target).await.expect("UDP load");
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("UDP handler capacity was not reached");
    for _ in 0..32 {
        client
            .send_to(b"overflow", target)
            .await
            .expect("UDP overflow");
    }
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            let (_, metrics) = http_get(running.http, "/metrics").await;
            if metric_value(&metrics, "kxed_udp_drop_total{reason=\"handler_capacity\"}") > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("UDP overload was not counted");
    let (_, metrics) = http_get(running.http, "/metrics").await;
    assert_eq!(metric_value(&metrics, "kxed_udp_handler_in_flight"), 256);
    assert_eq!(
        metric_value(&metrics, "kxed_udp_drop_total{reason=\"not_accepting\"}"),
        0
    );
    assert_eq!(
        metric_value(&metrics, "kxed_udp_drop_total{reason=\"too_large\"}"),
        0
    );

    UDP_HANDLER_RELEASE.store(true, Ordering::Release);
    running.shutdown().await.expect("UDP saturation shutdown");
}

fn encoded_len(value: &UdpPushBoundary) -> usize {
    let mut encoded = Vec::new();
    ciborium::ser::into_writer(value, &mut encoded).unwrap();
    encoded.len()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn udp_payload_limit_is_synchronous_and_loopback_safe() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .udp("main", UdpService::new(udp_payload_boundary))
        .start()
        .await
        .expect("start UDP boundary app");
    let client = tokio::net::UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("UDP boundary client");
    let app = running.app().clone();
    client
        .send_to(b"boundary", running.udp_addr("main").expect("UDP listener"))
        .await
        .expect("UDP boundary request");
    let mut buffer = vec![0_u8; 65_536];
    let (marker_len, _) = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        client.recv_from(&mut buffer),
    )
    .await
    .expect("UDP boundary marker timeout")
    .expect("UDP boundary marker");
    assert_eq!(&buffer[..marker_len], b"ok");
    #[cfg(target_os = "linux")]
    {
        let (payload_len, _) = tokio::time::timeout(
            kxed_core::testing::EVENT_LIMIT,
            client.recv_from(&mut buffer),
        )
        .await
        .expect("UDP max payload timeout")
        .expect("UDP max payload");
        assert_eq!(payload_len, MAX_UDP_PAYLOAD);
        assert!(buffer[..payload_len].iter().all(|byte| *byte == 7));
    }

    // CBOR 的 map 头、`payload` 键与数组头共 12 字节，每个小于 24 的元素占 1 字节。
    let maximum = UdpPushBoundary {
        payload: vec![8_u8; MAX_UDP_PAYLOAD - 12],
    };
    assert_eq!(encoded_len(&maximum), MAX_UDP_PAYLOAD);
    app.push(Uid(Bytes::from_static(UDP_BOUNDARY_UID)), maximum)
        .await
        .expect("typed UDP push at portable maximum");
    #[cfg(target_os = "linux")]
    {
        let (payload_len, _) = tokio::time::timeout(
            kxed_core::testing::EVENT_LIMIT,
            client.recv_from(&mut buffer),
        )
        .await
        .expect("typed UDP max payload timeout")
        .expect("typed UDP max payload");
        assert_eq!(payload_len, MAX_UDP_PAYLOAD);
        let pushed: UdpPushBoundary =
            kxed::__private::decode_payload(&buffer[..payload_len]).unwrap();
        assert_eq!(pushed.payload, vec![8_u8; MAX_UDP_PAYLOAD - 12]);
    }
    let oversized = UdpPushBoundary {
        payload: vec![9_u8; MAX_UDP_PAYLOAD - 11],
    };
    assert_eq!(encoded_len(&oversized), MAX_UDP_PAYLOAD + 1);
    assert_eq!(
        app.push(Uid(Bytes::from_static(UDP_BOUNDARY_UID)), oversized)
            .await,
        Err(kxed::presence::PushError::Rejected(Reject::TooLarge))
    );
    running.shutdown().await.expect("UDP boundary shutdown");
}

/// 伪造来源的 UDP 请求只能换来至多 3 倍字节的回复；`bind` 之后来源视为已认证，不再受限。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unbound_sources_get_at_most_three_times_their_inbound_bytes() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .udp("main", UdpService::new(udp_amplification))
        .start()
        .await
        .expect("start UDP amplification app");
    let client = tokio::net::UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("UDP amplification client");
    let target = running.udp_addr("main").expect("UDP listener");
    client
        .send_to(b"0123456789", target)
        .await
        .expect("UDP probe");
    assert_eq!(read_udp(&client).await, vec![2_u8; 30]);
    let (_, metrics) = http_get(running.http, "/metrics").await;
    assert_eq!(
        metric_value(
            &metrics,
            "kxed_udp_reply_reject_total{reason=\"amplification\"}"
        ),
        1
    );

    client
        .send_to(b"bind-first", target)
        .await
        .expect("UDP bind probe");
    #[cfg(target_os = "linux")]
    {
        let mut buffer = vec![0_u8; 65_536];
        let (length, _) = tokio::time::timeout(
            kxed_core::testing::EVENT_LIMIT,
            client.recv_from(&mut buffer),
        )
        .await
        .expect("bound reply timeout")
        .expect("bound reply");
        assert_eq!(length, MAX_UDP_PAYLOAD);
    }
    // handler 先 bind 再同步回复：绑定可见之后 in-flight 归零，说明这次回复的放大判定已经做完。
    let handled = async {
        loop {
            let (_, metrics) = http_get(running.http, "/metrics").await;
            if metric_value(&metrics, "kxed_udp_binding_in_flight") == 1
                && metric_value(&metrics, "kxed_udp_handler_in_flight") == 0
            {
                return metrics;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let metrics = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, handled)
        .await
        .expect("bound datagram handled");
    assert_eq!(
        metric_value(
            &metrics,
            "kxed_udp_reply_reject_total{reason=\"amplification\"}"
        ),
        1,
        "a bound source is not limited"
    );
    running
        .shutdown()
        .await
        .expect("UDP amplification shutdown");
}
