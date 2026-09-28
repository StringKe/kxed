//! 用户 `TcpFramer::decoder()` panic 只关闭那一条连接，accept 循环继续接新连接。

use kxed::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct FirstDecoderPanics {
    built: Arc<AtomicUsize>,
}

impl TcpFramer for FirstDecoderPanics {
    fn max_frame_len(&self) -> usize {
        LengthPrefixTcpFramer.max_frame_len()
    }

    fn decoder(&self) -> Box<dyn TcpDecoder> {
        if self.built.fetch_add(1, Ordering::SeqCst) == 0 {
            panic!("decoder construction fuse");
        }
        LengthPrefixTcpFramer.decoder()
    }

    fn encode(&self, payload: &[u8], destination: &mut BytesMut) -> Result<(), AppErr> {
        LengthPrefixTcpFramer.encode(payload, destination)
    }
}

async fn handler_panics(addr: std::net::SocketAddr) -> u64 {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET /metrics HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("request");
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .await
        .expect("response");
    response
        .lines()
        .find_map(|line| {
            line.strip_prefix("kxed_handler_panic_total ")?
                .trim()
                .parse()
                .ok()
        })
        .expect("kxed_handler_panic_total is exported")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_panicking_decoder_closes_only_its_connection() {
    let built = Arc::new(AtomicUsize::new(0));
    let running = App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_framer(FirstDecoderPanics {
            built: built.clone(),
        })
        .on_tcp(|mut socket, _ctx| async move {
            socket.send_bytes(Bytes::from_static(b"ready"))?;
            while socket.recv().await?.is_some() {}
            Ok(())
        })
        .start()
        .await
        .expect("start");
    let tcp = running.tcp.expect("TCP listener");

    let mut first = tokio::net::TcpStream::connect(tcp)
        .await
        .expect("first connect");
    let mut leftover = Vec::new();
    let closed =
        tokio::time::timeout(Duration::from_secs(5), first.read_to_end(&mut leftover)).await;

    let mut second = tokio::net::TcpStream::connect(tcp)
        .await
        .expect("second connect");
    let greeting = tokio::time::timeout(Duration::from_secs(5), async {
        let length = second.read_u32_le().await.expect("frame length") as usize;
        let mut body = vec![0; length];
        second.read_exact(&mut body).await.expect("frame body");
        body
    })
    .await;
    let panics = handler_panics(running.http).await;
    drop(second);
    running.shutdown().await.expect("shutdown");

    assert!(
        closed.is_ok(),
        "the connection whose decoder panicked must be closed"
    );
    assert!(leftover.is_empty(), "{leftover:?}");
    assert_eq!(
        greeting.expect("the accept loop must keep serving after a decoder panic"),
        b"ready"
    );
    assert_eq!(built.load(Ordering::SeqCst), 2);
    assert_eq!(panics, 1);
}
