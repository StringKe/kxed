mod capabilities;
mod config;
mod connection_drain;
mod connections;
mod default_assembly;
mod http_pipeline;
mod lifecycle;
mod management;
mod peer_departure;
mod protocols;
mod support;
mod udp;
mod ws_read_ahead;

use futures_util::StreamExt;
use kxed::bytes::BytesMut;
use kxed::config::ConfigRepository;
use kxed::error::Reject;
use kxed::http::RequestContext;
use kxed::limits::{MAX_TCP_PAYLOAD, MAX_UDP_PAYLOAD};
use kxed::net::codec::{Decoder, Encoder};
use kxed::net::{Tcp, TcpService, Udp, UdpService, Uid, Ws};
use kxed::prelude::*;
use kxed::task::TaskService;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;
use support::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const WS_UID: &[u8] = b"runtime-ws";
const TCP_UID: &[u8] = b"runtime-tcp";
const UDP_UID: &[u8] = b"runtime-udp";
const UDP_BOUNDARY_UID: &[u8] = b"u";
const UDP_AMPLIFICATION_UID: &[u8] = b"runtime-udp-amplification";
const PANIC_UID: &[u8] = b"runtime-panic";

static SLOW_RELEASE: AtomicBool = AtomicBool::new(false);
static ONCE_HITS: AtomicUsize = AtomicUsize::new(0);
static ONCE_MARKERS: AtomicUsize = AtomicUsize::new(0);
static UDP_HANDLER_RELEASE: AtomicBool = AtomicBool::new(false);
static UDP_HANDLER_HITS: AtomicUsize = AtomicUsize::new(0);
static PANIC_EVENT_HITS: AtomicUsize = AtomicUsize::new(0);

fn test_config(public: bool, jobs: bool, cron: bool) -> ConfigLoader {
    load_test_config(public, jobs, cron, None)
}

fn test_config_with_http_limit(max_in_flight: usize) -> ConfigLoader {
    load_test_config(true, true, true, Some(max_in_flight))
}

fn load_test_config(
    public: bool,
    jobs: bool,
    cron: bool,
    http_max_in_flight: Option<usize>,
) -> ConfigLoader {
    let loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.tcp.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.udp.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.public.enabled", public)
        .unwrap()
        .with_override("tasks.execution.enabled", jobs)
        .unwrap()
        .with_override("tasks.scheduling.enabled", cron)
        .unwrap();
    match http_max_in_flight {
        Some(value) => loader
            .with_override("server.http.max_in_flight", value)
            .unwrap(),
        None => loader,
    }
}

#[event]
#[derive(Debug, PartialEq, Eq)]
struct Notice {
    value: u32,
}

#[event]
struct OnceEvent {
    marker: bool,
}

#[on(OnceEvent)]
async fn count_once(event: OnceEvent) {
    let counter = if event.marker {
        &ONCE_MARKERS
    } else {
        &ONCE_HITS
    };
    counter.fetch_add(1, Ordering::SeqCst);
}

#[event]
struct SlowEvent {
    sequence: u16,
}

#[event]
struct BigNotice {
    payload: Vec<u8>,
}

#[event]
#[derive(Debug, PartialEq, Eq)]
struct UdpPushBoundary {
    payload: Vec<u8>,
}

#[on(SlowEvent)]
async fn block_event(_event: SlowEvent) {
    while !SLOW_RELEASE.load(Ordering::Acquire) {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

#[event]
struct PanicThenContinue;

#[on(PanicThenContinue)]
async fn panic_then_continue(_event: PanicThenContinue) {
    if PANIC_EVENT_HITS.fetch_add(1, Ordering::AcqRel) == 0 {
        panic!("intentional Event handler panic");
    }
}

#[derive(Serialize, Deserialize)]
struct GatewayTask;

#[task(max_input = 64, max_result = 64)]
impl NormalTask for GatewayTask {
    async fn run(self, _: &TaskCtx) -> std::result::Result<(), String> {
        Ok(())
    }
}

async fn with_context(_ctx: AppCtx) -> &'static str {
    "context-ok"
}

async fn websocket(mut socket: Ws) -> Result<(), AppErr> {
    socket.bind(Uid(Bytes::from_static(WS_UID)))?;
    socket.send(Notice { value: 1 })?;
    socket.send_bytes(Bytes::from_static(&[0xff, 0x00]))?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

async fn tcp(mut socket: Tcp) -> Result<(), AppErr> {
    socket.bind(Uid(Bytes::from_static(TCP_UID)))?;
    socket.send(Notice { value: 2 })?;
    socket.send_bytes(Bytes::new())?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

async fn udp(packet: Udp) -> Result<(), AppErr> {
    if packet.bytes() == &Bytes::from_static(b"limit") {
        let raw = packet.reply_bytes(Bytes::from(vec![0_u8; 65_537]));
        let event = packet.reply(BigNotice {
            payload: vec![0_u8; 65_537],
        });
        let marker = if raw == Err(Reject::TooLarge) && event == Err(Reject::TooLarge) {
            Bytes::from_static(b"limited")
        } else {
            Bytes::from_static(b"wrong")
        };
        packet.reply_bytes(marker)?;
        return Ok(());
    }
    packet.bind(Uid(Bytes::from_static(UDP_UID)))?;
    packet.reply(Notice { value: 3 })?;
    Ok(())
}

async fn saturated_udp(_packet: Udp) -> Result<(), AppErr> {
    UDP_HANDLER_HITS.fetch_add(1, Ordering::AcqRel);
    while !UDP_HANDLER_RELEASE.load(Ordering::Acquire) {
        tokio::task::yield_now().await;
    }
    Ok(())
}

async fn udp_payload_boundary(packet: Udp) -> Result<(), AppErr> {
    packet.bind(Uid(Bytes::from_static(UDP_BOUNDARY_UID)))?;
    let oversized = packet.reply_bytes(Bytes::from(vec![0_u8; MAX_UDP_PAYLOAD + 1]));
    let marker = if oversized == Err(Reject::TooLarge) {
        Bytes::from_static(b"ok")
    } else {
        Bytes::from_static(b"bad")
    };
    packet.reply_bytes(marker)?;
    packet.reply_bytes(Bytes::from(vec![7_u8; MAX_UDP_PAYLOAD]))?;
    Ok(())
}

/// 未绑定来源收到 10 字节：回复累计不超过 30 字节，第 31 字节起计入反放大拒绝。
async fn udp_amplification(packet: Udp) -> Result<(), AppErr> {
    if packet.bytes().as_ref() == b"bind-first" {
        packet.bind(Uid(Bytes::from_static(UDP_AMPLIFICATION_UID)))?;
        packet.reply_bytes(Bytes::from(vec![9_u8; MAX_UDP_PAYLOAD]))?;
        return Ok(());
    }
    if packet.reply_bytes(Bytes::from(vec![1_u8; 31])) != Err(Reject::TooLarge) {
        return Ok(());
    }
    packet.reply_bytes(Bytes::from(vec![2_u8; 30]))?;
    Ok(())
}

async fn panicking_tcp(socket: Tcp) -> Result<(), AppErr> {
    socket.bind(Uid(Bytes::from_static(PANIC_UID)))?;
    panic!("intentional TCP handler panic")
}

/// 大端 `u32` 长度前缀；写端拒绝 `[0xee]`，用来验证 codec 编码失败的处置。
struct BigEndianCodec;

impl Decoder for BigEndianCodec {
    type Item = BytesMut;
    type Error = AppErr;

    fn decode(&mut self, source: &mut BytesMut) -> Result<Option<BytesMut>, AppErr> {
        if source.len() < 4 {
            return Ok(None);
        }
        let payload_len = u32::from_be_bytes(source[..4].try_into().unwrap()) as usize;
        if payload_len > MAX_TCP_PAYLOAD {
            return Err(AppErr::new(
                kxed::axum::http::StatusCode::BAD_REQUEST,
                "custom frame is too large",
            ));
        }
        if source.len() < payload_len + 4 {
            return Ok(None);
        }
        let _ = source.split_to(4);
        Ok(Some(source.split_to(payload_len)))
    }
}

impl Encoder<Bytes> for BigEndianCodec {
    type Error = AppErr;

    fn encode(&mut self, payload: Bytes, destination: &mut BytesMut) -> Result<(), AppErr> {
        if payload.as_ref() == [0xee] {
            return Err(AppErr::new(
                kxed::axum::http::StatusCode::BAD_REQUEST,
                "intentional custom encoder rejection",
            ));
        }
        destination.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        destination.extend_from_slice(&payload);
        Ok(())
    }
}

async fn custom_framed_tcp(mut socket: Tcp) -> Result<(), AppErr> {
    socket.send(Notice { value: 77 })?;
    while let Some(frame) = socket.recv().await? {
        if frame == Bytes::from_static(b"writer-error") {
            socket.send_bytes(Bytes::from_static(&[0xee]))?;
        } else {
            socket.send_bytes(frame)?;
        }
    }
    Ok(())
}
