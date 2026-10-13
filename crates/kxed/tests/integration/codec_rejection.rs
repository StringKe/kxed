use kxed::error::Reject;
use kxed::net::{Tcp, TcpService, Udp, UdpService, Uid};
use kxed::prelude::*;
use kxed::presence::{BroadcastError, PushError};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const UID: &[u8] = b"codec-rejection-user";
const TOPIC: &str = "codec-rejection-topic";

fn reject_encoding<S: serde::Serializer>(_: &u8, _: S) -> Result<S::Ok, S::Error> {
    Err(serde::ser::Error::custom(
        "the business value cannot be encoded",
    ))
}

#[event]
struct InvalidEvent {
    #[serde(serialize_with = "reject_encoding")]
    value: u8,
}

#[event]
struct ValidEvent {
    value: u8,
}

async fn tcp(mut socket: Tcp) -> Result<(), AppErr> {
    socket.bind(Uid(Bytes::from_static(UID)))?;
    socket.join(TOPIC)?;
    socket.send_bytes(Bytes::from_static(b"ready"))?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

async fn read_frame(stream: &mut tokio::net::TcpStream) -> Vec<u8> {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        let length = stream.read_u32_le().await.unwrap() as usize;
        let mut body = vec![0; length];
        stream.read_exact(&mut body).await.unwrap();
        body
    })
    .await
    .unwrap()
}

#[test]
fn prefixed_encoding_keeps_codec_and_size_rejections_distinct() {
    assert_eq!(
        kxed::__private::postcard_bytes_prefixed(&InvalidEvent { value: 1 }, b"tag"),
        Err(Reject::Encode)
    );
    assert_eq!(
        kxed::__private::postcard_bytes_prefixed(&1_u8, &vec![0; kxed::limits::MAX_TCP_PAYLOAD]),
        Err(Reject::TooLarge)
    );
}

#[tokio::test]
async fn failed_event_encoding_does_not_deliver_or_remove_a_live_connection() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .tcp("main", TcpService::new(tcp))
        .udp(
            "main",
            UdpService::new(|packet: Udp| async move {
                let rejected = packet.reply(InvalidEvent { value: 5 });
                packet.reply(ValidEvent {
                    value: if rejected == Err(Reject::Encode) {
                        9
                    } else {
                        0
                    },
                })?;
                Ok(())
            }),
        )
        .start()
        .await
        .unwrap();
    let mut stream = tokio::net::TcpStream::connect(running.tcp_addr("main").unwrap())
        .await
        .unwrap();
    assert_eq!(read_frame(&mut stream).await, b"ready");
    let context = running.app().clone();
    let pushed = context
        .push(Uid(Bytes::from_static(UID)), InvalidEvent { value: 2 })
        .await;
    let broadcast = context.broadcast(TOPIC, InvalidEvent { value: 3 }).await;
    let absent = tokio::time::timeout(Duration::from_millis(30), stream.read_u32_le()).await;
    context
        .push(Uid(Bytes::from_static(UID)), ValidEvent { value: 4 })
        .await
        .unwrap();
    assert_eq!(
        read_frame(&mut stream).await,
        kxed::__private::payload_bytes(&ValidEvent { value: 4 })
            .unwrap()
            .to_vec()
    );
    let udp = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    udp.send_to(b"reply", running.udp_addr("main").unwrap())
        .await
        .unwrap();
    let mut packet = [0; 64];
    let (length, _) =
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, udp.recv_from(&mut packet))
            .await
            .unwrap()
            .unwrap();
    stream.shutdown().await.unwrap();
    running.shutdown().await.unwrap();
    assert!(
        absent.is_err(),
        "an invalid Event reached the TCP connection"
    );
    assert_eq!(pushed, Err(PushError::Rejected(Reject::Encode)));
    assert_eq!(broadcast, Err(BroadcastError::Rejected(Reject::Encode)));
    assert_eq!(
        &packet[..length],
        &kxed::__private::payload_bytes(&ValidEvent { value: 9 }).unwrap()[..],
        "UDP must reject the codec failure and deliver the following valid reply"
    );
}
