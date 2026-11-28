//! 所有上下文同一套 `state`、`require_state`、`config`：HTTP、WebSocket、业务 TCP、UDP、Task 与 `Running`
//! 读到同一份 `App::provide` 的值和同一个 `ConfigSection`，缺失的 state 都是 500 `state_not_registered`。

use crate::transport_limits::{http_get, split_response};
use futures_util::StreamExt;
use kxed::net::{Tcp, TcpService, Udp, UdpService, Ws};
use kxed::prelude::*;
use kxed::task::TaskOutputError;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Greeting(&'static str);

struct Missing;

#[derive(Deserialize, ConfigSection)]
#[config(namespace = "context_access")]
struct ContextAccessConfig {
    #[config(default = "compiled")]
    label: String,
}

const EXPECTED: &str = "hello:configured";

fn line(greeting: &Greeting, config: &ContextAccessConfig) -> String {
    format!("{}:{}", greeting.0, config.label)
}

#[derive(Serialize, Deserialize)]
struct ReadContext {
    missing: bool,
}

#[task]
impl NormalTask for ReadContext {
    async fn run(self, ctx: &TaskCtx) -> Result<String, AppErr> {
        if self.missing {
            ctx.require_state::<Missing>()?;
        }
        Ok(line(
            &*ctx.require_state::<Greeting>()?,
            &*ctx.config::<ContextAccessConfig>()?,
        ))
    }
}

async fn http(ctx: AppCtx) -> Result<String, AppErr> {
    Ok(line(
        &*ctx.require_state::<Greeting>()?,
        &*ctx.config::<ContextAccessConfig>()?,
    ))
}

async fn websocket(socket: Ws) -> Result<(), AppErr> {
    let reply = line(
        &*socket.require_state::<Greeting>()?,
        &*socket.config::<ContextAccessConfig>()?,
    );
    socket.send_text_wait(reply).await?;
    Ok(())
}

async fn tcp(mut socket: Tcp) -> Result<(), AppErr> {
    let reply = line(
        &*socket.require_state::<Greeting>()?,
        &*socket.config::<ContextAccessConfig>()?,
    );
    socket.send_bytes(Bytes::from(reply))?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

async fn udp(packet: Udp) -> Result<(), AppErr> {
    let reply = line(
        &*packet.require_state::<Greeting>()?,
        &*packet.config::<ContextAccessConfig>()?,
    );
    packet.reply_bytes(Bytes::from(reply))?;
    Ok(())
}

fn app() -> App {
    App::new()
        .config(
            crate::ephemeral::config()
                .with_override("context_access.label", "configured")
                .expect("override"),
        )
        .provide(Greeting("hello"))
        .routes(|router| {
            router.get("/describe", http);
            router.get("/missing", |ctx: AppCtx| async move {
                ctx.require_state::<Missing>().map(|_| "present")
            });
            router.ws("/socket", websocket);
        })
        .tcp("main", TcpService::new(tcp))
        .udp("main", UdpService::new(udp))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_context_reads_provided_state_and_typed_config_the_same_way() {
    let running = app().start().await.expect("start");

    let response = http_get(running.http, "/describe", "").await;
    assert_eq!(split_response(&response), (200, EXPECTED), "{response}");

    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{}/socket", running.http))
        .await
        .expect("WebSocket connect");
    let message = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, socket.next())
        .await
        .expect("WebSocket reply in time")
        .expect("WebSocket frame")
        .expect("WebSocket read");
    assert_eq!(message.to_text().unwrap(), EXPECTED);

    let mut stream = tokio::net::TcpStream::connect(running.tcp_addr("main").unwrap())
        .await
        .expect("TCP connect");
    let length = stream.read_u32_le().await.expect("TCP frame length") as usize;
    let mut frame = vec![0_u8; length];
    stream.read_exact(&mut frame).await.expect("TCP frame body");
    assert_eq!(frame, EXPECTED.as_bytes());
    stream.shutdown().await.expect("TCP close");

    let client = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    client
        .send_to(b"describe", running.udp_addr("main").unwrap())
        .await
        .unwrap();
    let mut datagram = [0_u8; 64];
    let (length, _) = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        client.recv_from(&mut datagram),
    )
    .await
    .expect("UDP reply in time")
    .expect("UDP reply");
    assert_eq!(&datagram[..length], EXPECTED.as_bytes());

    let task = running
        .submit(ReadContext { missing: false })
        .await
        .expect("submit");
    assert_eq!(task.output().await.expect("Task output"), EXPECTED);

    let greeting = running.require_state::<Greeting>().unwrap();
    let config = running.config::<ContextAccessConfig>().unwrap();
    assert_eq!(line(&greeting, &config), EXPECTED);
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_state_is_a_500_state_not_registered_on_every_context() {
    let running = app().start().await.expect("start");

    let response = http_get(running.http, "/missing", "").await;
    let (status, body) = split_response(&response);
    assert_eq!(status, 500, "{response}");
    let body: serde_json::Value = serde_json::from_str(body).expect("JSON error body");
    assert_eq!(body["error"], "state_not_registered", "{body}");
    assert_eq!(body["message"], "internal error", "{body}");

    let task = running
        .submit(ReadContext { missing: true })
        .await
        .expect("submit");
    match task.output().await {
        Err(TaskOutputError::Business(error)) => {
            assert_eq!(error.status().as_u16(), 500);
            assert_eq!(error.code(), Some("state_not_registered"));
        }
        other => panic!("a missing state inside a Task must be its business error: {other:?}"),
    }

    let Err(missing) = running.require_state::<Missing>() else {
        panic!("an absent state must be state_not_registered");
    };
    assert_eq!(missing.status().as_u16(), 500);
    assert_eq!(missing.code(), Some("state_not_registered"));
    assert!(running.state::<Missing>().is_none());
    running.shutdown().await.expect("shutdown");
}
