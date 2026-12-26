use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use bytes::Bytes;
use tokio::net::UdpSocket;

use super::*;

#[derive(Clone, Copy)]
struct ColonCodec;

impl UdpRpcCodec<String, String> for ColonCodec {
    type Id = u64;

    fn encode(&self, id: &Self::Id, request: &String) -> Result<Bytes, String> {
        Ok(Bytes::from(format!("{id}:{request}")))
    }

    fn decode(&self, datagram: &[u8]) -> Result<(Self::Id, String), String> {
        let text = std::str::from_utf8(datagram).map_err(|error| error.to_string())?;
        let (id, body) = text
            .split_once(':')
            .ok_or_else(|| "missing separator".to_owned())?;
        let id = id.parse::<u64>().map_err(|error| error.to_string())?;
        Ok((id, body.to_owned()))
    }
}

#[tokio::test]
async fn udp_rpc_client_resends_matches_correlation_id_and_cleans_waiter_on_cancel() {
    let server_socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let server_addr = server_socket.local_addr().unwrap();
    let received_attempts = Arc::new(AtomicUsize::new(0));
    let attempts_ref = Arc::clone(&received_attempts);

    let server = tokio::spawn(async move {
        let mut buf = [0_u8; 1024];
        loop {
            let Ok((len, peer)) = server_socket.recv_from(&mut buf).await else {
                break;
            };
            let text = std::str::from_utf8(&buf[..len]).unwrap().to_owned();
            let (id, payload) = text.split_once(':').unwrap();
            if payload == "drop-first" {
                let seen = attempts_ref.fetch_add(1, Ordering::SeqCst) + 1;
                if seen < 2 {
                    continue;
                }
                let reply = format!("{id}:recovered");
                server_socket.send_to(reply.as_bytes(), peer).await.unwrap();
            } else if payload == "never-reply" {
                continue;
            } else {
                let reply = format!("{id}:echo-{payload}");
                server_socket.send_to(reply.as_bytes(), peer).await.unwrap();
            }
        }
    });

    let options = UdpRpcOptions::default()
        .with_resend_interval(Duration::from_millis(30))
        .with_max_attempts(4);
    let client = UdpRpcClient::connect(server_addr, ColonCodec, options)
        .await
        .unwrap();

    let reply = client.call(&"drop-first".to_owned()).await.unwrap();
    assert_eq!(reply, "recovered");
    assert_eq!(received_attempts.load(Ordering::SeqCst), 2);
    assert_eq!(client.in_flight(), 0);

    let cancelled = tokio::time::timeout(
        Duration::from_millis(20),
        client.call(&"never-reply".to_owned()),
    )
    .await;
    assert!(cancelled.is_err());
    assert_eq!(client.in_flight(), 0);

    let timeout = client
        .call_once_for(&"never-reply".to_owned(), Duration::from_millis(25))
        .await;
    assert!(matches!(
        timeout,
        Err(UdpRpcError::Timeout { attempts: 1, .. })
    ));
    assert_eq!(client.in_flight(), 0);

    server.abort();
}

#[tokio::test]
async fn udp_window_one_reclaims_on_external_cancel_and_allows_id_reuse() {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        let server_socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let server_addr = server_socket.local_addr().unwrap();
        let (seen_tx, seen_rx) = tokio::sync::oneshot::channel();
        let seen_tx = Arc::new(parking_lot::Mutex::new(Some(seen_tx)));
        let seen_tx_server = Arc::clone(&seen_tx);

        let server = tokio::spawn(async move {
            let mut buf = [0_u8; 1024];
            loop {
                let Ok((len, peer)) = server_socket.recv_from(&mut buf).await else {
                    break;
                };
                let text = std::str::from_utf8(&buf[..len]).unwrap().to_owned();
                let (id, payload) = text.split_once(':').unwrap();
                if payload == "slow" {
                    if let Some(tx) = seen_tx_server.lock().take() {
                        let _ = tx.send(());
                    }
                    continue;
                }
                let reply = format!("{id}:ok-{payload}");
                server_socket.send_to(reply.as_bytes(), peer).await.unwrap();
            }
        });

        let options = UdpRpcOptions::default()
            .with_max_in_flight(1)
            .with_resend_interval(Duration::from_secs(2))
            .with_max_attempts(1);
        let client = UdpRpcClient::connect(server_addr, ColonCodec, options)
            .await
            .unwrap();

        let first = client.clone();
        let task = tokio::spawn(async move {
            first
                .call_with_id(7, &"slow".to_owned(), 1, Duration::from_secs(2))
                .await
        });
        seen_rx.await.unwrap();
        task.abort();
        assert!(task.await.is_err());
        assert_eq!(client.in_flight(), 0);

        let reused = client
            .call_with_id(7, &"reused".to_owned(), 1, Duration::from_secs(1))
            .await
            .unwrap();
        assert_eq!(reused, "ok-reused");
        assert_eq!(client.in_flight(), 0);

        server.abort();
    })
    .await
    .expect("udp test exceeded hard timeout");
}
