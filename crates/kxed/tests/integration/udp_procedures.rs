//! 业务 UDP 上的 procedure 适配器：一个数据报一个调用，只承载 `idempotent` 的 procedure。

use bytes::Bytes;
use kxed::net::{TcpService, UdpService};
use kxed::prelude::*;
use kxed::testing::EVENT_LIMIT;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};

static EXECUTIONS: AtomicUsize = AtomicUsize::new(0);
static LOSSY_TICKS_STARTED: AtomicUsize = AtomicUsize::new(0);
static ORDERED_TICKS_STARTED: AtomicUsize = AtomicUsize::new(0);
static INTERNAL_TICKS_STARTED: AtomicUsize = AtomicUsize::new(0);

#[query(name = "udp_it.ping", public)]
async fn ping(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("pong".to_owned())
}

#[query(name = "udp_it.secret")]
async fn secret(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("hidden".to_owned())
}

#[mutation(name = "udp_it.write", public)]
async fn write(_ctx: &AppCtx) -> Result<(), AppErr> {
    Ok(())
}

#[mutation(name = "udp_it.tally", public, idempotent)]
async fn tally(_ctx: &AppCtx) -> Result<usize, AppErr> {
    Ok(EXECUTIONS.fetch_add(1, Ordering::SeqCst) + 1)
}

#[subscription(name = "udp_it.ticks_lossy", public, delivery = "lossy")]
async fn ticks_lossy(_ctx: &AppCtx) -> Result<Streamed<u32>, AppErr> {
    LOSSY_TICKS_STARTED.fetch_add(1, Ordering::SeqCst);
    Ok(Streamed::new(futures_util::stream::iter([Ok(1)])))
}

#[subscription(name = "udp_it.ticks_ordered", public)]
async fn ticks_ordered(_ctx: &AppCtx) -> Result<Streamed<u32>, AppErr> {
    ORDERED_TICKS_STARTED.fetch_add(1, Ordering::SeqCst);
    Ok(Streamed::new(futures_util::stream::empty()))
}

#[subscription(name = "udp_it.ticks_internal", internal, delivery = "lossy")]
async fn ticks_internal(_ctx: &AppCtx) -> Result<Streamed<u32>, AppErr> {
    INTERNAL_TICKS_STARTED.fetch_add(1, Ordering::SeqCst);
    Ok(Streamed::new(futures_util::stream::empty()))
}

async fn start() -> kxed::app::Running {
    App::new()
        .config(crate::ephemeral::config())
        .udp("rpc", UdpService::procedures())
        .start()
        .await
        .expect("start")
}

async fn client(running: &kxed::app::Running) -> UdpSocket {
    let addr = running.udp_addr("rpc").expect("UDP listener");
    let socket = UdpSocket::bind((addr.ip(), 0)).await.expect("bind");
    socket.connect(addr).await.expect("connect");
    socket
}

fn encode(value: &Value) -> Vec<u8> {
    let mut payload = Vec::new();
    ciborium::into_writer(value, &mut payload).unwrap();
    payload
}

async fn exchange(socket: &UdpSocket, datagram: &[u8]) -> Value {
    socket.send(datagram).await.expect("send");
    let mut buffer = vec![0_u8; 65_536];
    let length = tokio::time::timeout(EVENT_LIMIT, socket.recv(&mut buffer))
        .await
        .expect("a reply arrives")
        .expect("recv");
    ciborium::from_reader(&buffer[..length]).expect("the reply is CBOR")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_udp_datagram_runs_a_public_query() {
    let running = start().await;
    let socket = client(&running).await;

    let reply = exchange(
        &socket,
        &encode(&json!({ "corr": 1, "name": "udp_it.ping" })),
    )
    .await;

    assert_eq!(reply["corr"], 1);
    assert_eq!(reply["kind"], "item");
    assert_eq!(reply["payload"], "pong");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_anonymous_udp_datagram_cannot_run_a_protected_query() {
    let running = start().await;
    let socket = client(&running).await;

    let reply = exchange(
        &socket,
        &encode(&json!({ "corr": 2, "name": "udp_it.secret" })),
    )
    .await;

    assert_eq!(reply["kind"], "error");
    assert_eq!(reply["payload"]["status"], 401);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_udp_datagram_cannot_run_a_non_idempotent_mutation() {
    let running = start().await;
    let socket = client(&running).await;

    let reply = exchange(
        &socket,
        &encode(&json!({ "corr": 3, "name": "udp_it.write" })),
    )
    .await;

    assert_eq!(reply["corr"], 3);
    assert_eq!(reply["kind"], "error");
    assert_eq!(
        reply["payload"]["error"],
        "procedure_not_supported_on_transport"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_retransmitted_corr_replays_the_first_response() {
    let running = start().await;
    let socket = client(&running).await;
    let before = EXECUTIONS.load(Ordering::SeqCst);
    let datagram = encode(&json!({ "corr": 4, "name": "udp_it.tally" }));

    let first = exchange(&socket, &datagram).await;
    let second = exchange(&socket, &datagram).await;

    assert_eq!(first, second);
    assert_eq!(EXECUTIONS.load(Ordering::SeqCst), before + 1);
}

async fn tcp_send(stream: &mut TcpStream, frame: &Value) {
    let data = encode(frame);
    stream.write_u32_le(data.len() as u32).await.unwrap();
    stream.write_all(&data).await.unwrap();
}

async fn tcp_read(stream: &mut TcpStream) -> Value {
    let len = tokio::time::timeout(EVENT_LIMIT, stream.read_u32_le())
        .await
        .expect("tcp frame length")
        .unwrap();
    let mut data = vec![0_u8; len as usize];
    tokio::time::timeout(EVENT_LIMIT, stream.read_exact(&mut data))
        .await
        .expect("tcp frame payload")
        .unwrap();
    ciborium::from_reader(data.as_slice()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn udp_rejects_streams_before_running_handler_while_raw_push_and_tcp_streams_work() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .udp("rpc", UdpService::procedures())
        .udp(
            "raw",
            UdpService::new(|datagram| async move {
                datagram.reply_bytes(Bytes::from_static(b"pushed"))?;
                Ok(())
            }),
        )
        .tcp("rpc", TcpService::procedures())
        .start()
        .await
        .expect("start");
    let socket = client(&running).await;

    let lossy_before = LOSSY_TICKS_STARTED.load(Ordering::SeqCst);
    let ordered_before = ORDERED_TICKS_STARTED.load(Ordering::SeqCst);
    let internal_before = INTERNAL_TICKS_STARTED.load(Ordering::SeqCst);

    let lossy_reply = exchange(
        &socket,
        &encode(&json!({ "corr": 11, "name": "udp_it.ticks_lossy" })),
    )
    .await;
    assert_eq!(lossy_reply["corr"], 11);
    assert_eq!(lossy_reply["kind"], "error", "{lossy_reply}");
    assert_eq!(lossy_reply["payload"]["status"], 400, "{lossy_reply}");
    assert_eq!(
        lossy_reply["payload"]["error"], "procedure_not_supported_on_transport",
        "{lossy_reply}"
    );
    assert_eq!(
        LOSSY_TICKS_STARTED.load(Ordering::SeqCst),
        lossy_before,
        "lossy stream handler must not run when UDP rejects the call"
    );

    let ordered_reply = exchange(
        &socket,
        &encode(&json!({ "corr": 12, "name": "udp_it.ticks_ordered" })),
    )
    .await;
    assert_eq!(ordered_reply["kind"], "error", "{ordered_reply}");
    assert_eq!(ordered_reply["payload"]["status"], 400, "{ordered_reply}");
    assert_eq!(
        ordered_reply["payload"]["error"],
        "procedure_not_supported_on_transport"
    );
    assert_eq!(ORDERED_TICKS_STARTED.load(Ordering::SeqCst), ordered_before);

    let internal_reply = exchange(
        &socket,
        &encode(&json!({ "corr": 13, "name": "udp_it.ticks_internal" })),
    )
    .await;
    let unknown_reply = exchange(
        &socket,
        &encode(&json!({ "corr": 14, "name": "udp_it.does_not_exist" })),
    )
    .await;
    assert_eq!(internal_reply["payload"]["status"], 404);
    assert_eq!(internal_reply["payload"], unknown_reply["payload"]);
    assert_eq!(
        INTERNAL_TICKS_STARTED.load(Ordering::SeqCst),
        internal_before
    );

    let raw_addr = running.udp_addr("raw").expect("raw UDP listener");
    let raw_socket = UdpSocket::bind((raw_addr.ip(), 0)).await.unwrap();
    raw_socket.connect(raw_addr).await.unwrap();
    raw_socket.send(b"ping").await.unwrap();
    let mut raw_buf = [0_u8; 64];
    let n = tokio::time::timeout(EVENT_LIMIT, raw_socket.recv(&mut raw_buf))
        .await
        .expect("raw datagram reply")
        .unwrap();
    assert_eq!(&raw_buf[..n], b"pushed");

    let mut tcp = TcpStream::connect(running.tcp_addr("rpc").expect("TCP listener"))
        .await
        .unwrap();
    tcp_send(&mut tcp, &json!({ "kind": "auth" })).await;
    tcp_send(
        &mut tcp,
        &json!({ "corr": 21, "kind": "call", "name": "udp_it.ticks_lossy" }),
    )
    .await;
    let first = tcp_read(&mut tcp).await;
    assert_eq!(first["kind"], "item", "{first}");
    assert_eq!(first["payload"], 1, "{first}");
    let done = tcp_read(&mut tcp).await;
    assert_eq!(done["kind"], "done", "{done}");
    assert_eq!(LOSSY_TICKS_STARTED.load(Ordering::SeqCst), lossy_before + 1);

    drop(tcp);
    drop(raw_socket);
    drop(socket);
    running.shutdown().await.unwrap();
}
