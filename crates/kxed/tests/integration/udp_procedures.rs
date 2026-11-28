//! 业务 UDP 上的 procedure 适配器：一个数据报一个调用，只承载 `idempotent` 的 procedure。

use kxed::net::UdpService;
use kxed::prelude::*;
use kxed::testing::EVENT_LIMIT;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::net::UdpSocket;

static EXECUTIONS: AtomicUsize = AtomicUsize::new(0);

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
