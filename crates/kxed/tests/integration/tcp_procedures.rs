//! 业务 TCP 上的 procedure 适配器：首帧 `auth`，之后每帧一个调用，回帧是 CBOR 编码的 `Frame`。

use kxed::net::TcpService;
use kxed::prelude::*;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[query(name = "tcp_it.ping", public)]
async fn ping(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("pong".to_owned())
}

async fn send_frame(stream: &mut tokio::net::TcpStream, frame: Value) {
    let mut payload = Vec::new();
    ciborium::into_writer(&frame, &mut payload).unwrap();
    let mut wire = (payload.len() as u32).to_le_bytes().to_vec();
    wire.extend_from_slice(&payload);
    stream.write_all(&wire).await.unwrap();
}

async fn read_frame(stream: &mut tokio::net::TcpStream) -> Value {
    let mut len = [0u8; 4];
    stream.read_exact(&mut len).await.unwrap();
    let mut payload = vec![0u8; u32::from_le_bytes(len) as usize];
    stream.read_exact(&mut payload).await.unwrap();
    ciborium::from_reader(payload.as_slice()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tcp_connection_runs_procedures_after_the_auth_frame() {
    let running = App::new()
        .config(
            crate::ephemeral::config()
                .with_override("rpc.min_api_version", 2)
                .unwrap(),
        )
        .tcp("rpc", TcpService::procedures())
        .start()
        .await
        .expect("start");
    let addr = running.tcp_addr("rpc").expect("TCP listener");
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");

    send_frame(&mut stream, json!({ "kind": "auth" })).await;
    send_frame(
        &mut stream,
        json!({ "corr": 0, "kind": "call", "name": "tcp_it.ping", "api_version": 1 }),
    )
    .await;
    let error = read_frame(&mut stream).await;
    assert_eq!(error["corr"], 0, "{error}");
    assert_eq!(error["kind"], "error", "{error}");
    assert_eq!(error["payload"]["status"], 426, "{error}");
    assert_eq!(error["payload"]["error"], "rpc_upgrade_required");

    send_frame(
        &mut stream,
        json!({ "corr": 1, "kind": "call", "name": "tcp_it.ping", "api_version": 2 }),
    )
    .await;

    let first = read_frame(&mut stream).await;
    assert_eq!(first["corr"], 1);
    assert_eq!(first["kind"], "item");
    assert_eq!(first["payload"], "pong");
    let done = read_frame(&mut stream).await;
    assert_eq!(done["kind"], "done");

    for corr in 2..=70_u64 {
        send_frame(
            &mut stream,
            json!({ "corr": corr, "kind": "call", "name": "tcp_it.ping", "input": null }),
        )
        .await;
        let item = read_frame(&mut stream).await;
        assert_eq!(item["corr"], corr);
        assert_eq!(item["kind"], "item");
        let fin = read_frame(&mut stream).await;
        assert_eq!(fin["kind"], "done");
    }

    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_first_tcp_frame_must_be_auth() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .tcp("rpc", TcpService::procedures())
        .start()
        .await
        .expect("start");
    let addr = running.tcp_addr("rpc").expect("TCP listener");
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");

    send_frame(
        &mut stream,
        json!({ "corr": 1, "kind": "call", "name": "tcp_it.ping", "input": null }),
    )
    .await;

    let mut received = Vec::new();
    stream
        .read_to_end(&mut received)
        .await
        .expect("the server closes");
    assert!(received.is_empty(), "no frame is written before auth");

    running.shutdown().await.expect("shutdown");
}
