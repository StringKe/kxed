use super::support::{IO_LIMIT, config, connect, payload, read_frame, text, write_frame};
use crate::load::{CallFuture, Client, OpenFuture, Outcome, Target};
use bytes::Bytes;
use kxed::app::AppCtxAccess as _;
use kxed::error::Reject;
use kxed::net::{Tcp, TcpService, Uid};
use kxed::prelude::event;
use kxed::presence::{AppCtxPush, PushError};
use kxed::{App, AppCtx, AppErr};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::net::TcpStream;

const PAYLOAD_BYTES: usize = 64;
const BIND: u8 = b'B';
const PUSH: u8 = b'P';
const PUSHED: u8 = 0;
const BUSY: u8 = 1;
const BOUND: &[u8] = b"bound";

#[event]
struct SurfacePush {
    payload: Bytes,
}

/// 每条客户端持有两条业务 TCP 连接：target 绑定独占 uid，trigger 发帧让服务端经 `push` 按 uid 查路由并投递到 target。
/// 一次操作从 trigger 发帧起到 target 收到同序号事件为止，覆盖 presence 路由查找、事件编码与目标连接写队列。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    if mode != "kxed" {
        return Err(format!("S9 has no mode {mode}"));
    }
    let running = App::new()
        .config(config(&[])?)
        .tcp("main", TcpService::new(serve))
        .start()
        .await
        .map_err(text)?;
    let addr = running
        .tcp_addr("main")
        .ok_or("business TCP listener is disabled")?;
    let serial = Arc::new(AtomicU64::new(0));
    let open = move || -> OpenFuture {
        let uid = format!("s9-{}", serial.fetch_add(1, Ordering::Relaxed)).into_bytes();
        Box::pin(async move { Ok(Box::new(Pair::open(addr, uid).await?) as Box<dyn Client>) })
    };
    Ok(Target::new(
        open,
        Box::pin(async move { running.shutdown().await.map_err(text) }),
    ))
}

async fn serve(mut tcp: Tcp) -> Result<(), AppErr> {
    let ctx = tcp.app().clone();
    while let Some(frame) = tcp.recv().await? {
        let reply = match frame.first() {
            Some(&BIND) => match tcp.bind(Uid(frame.slice(1..))) {
                Ok(()) => Bytes::from_static(BOUND),
                Err(error) => Bytes::from(format!("bind {error}")),
            },
            Some(&PUSH) => push(&ctx, frame.slice(1..)).await,
            _ => Bytes::from_static(b"unknown frame"),
        };
        if tcp.send_bytes(reply).is_err() {
            break;
        }
    }
    Ok(())
}

/// push 帧体为 1 字节 uid 长度、uid、事件 payload；应答 1 字节状态，其他拒绝附带原因文本。
async fn push(ctx: &AppCtx, body: Bytes) -> Bytes {
    let Some(&len) = body.first() else {
        return Bytes::from_static(b"\x02empty push frame");
    };
    let len = usize::from(len);
    if body.len() < 1 + len {
        return Bytes::from_static(b"\x02truncated push frame");
    }
    let event = SurfacePush {
        payload: body.slice(1 + len..),
    };
    match ctx.push(Uid(body.slice(1..1 + len)), event).await {
        Ok(true) => Bytes::from_static(&[PUSHED]),
        Ok(false) => Bytes::from_static(b"\x02push offline"),
        Err(PushError::Rejected(Reject::Busy)) => Bytes::from_static(&[BUSY]),
        Err(error) => Bytes::from(format!("\x02push {error}")),
    }
}

struct Pair {
    target: TcpStream,
    trigger: TcpStream,
    uid: Vec<u8>,
    sequence: u64,
    buffer: Vec<u8>,
    prefix: Bytes,
}

impl Pair {
    async fn open(addr: SocketAddr, uid: Vec<u8>) -> Result<Self, String> {
        let mut target = connect(addr).await?;
        let mut buffer = Vec::new();
        let mut hello = vec![BIND];
        hello.extend_from_slice(&uid);
        let bind = async {
            write_frame(&mut target, &hello).await?;
            read_frame(&mut target, &mut buffer).await
        };
        tokio::time::timeout(IO_LIMIT, bind)
            .await
            .map_err(|_| "bind timed out".to_string())?
            .map_err(text)?;
        if buffer != BOUND {
            return Err(format!(
                "bind refused: {}",
                String::from_utf8_lossy(&buffer)
            ));
        }
        let trigger = connect(addr).await?;
        let prefix = event_prefix()?;
        Ok(Self {
            target,
            trigger,
            uid,
            sequence: 0,
            buffer,
            prefix,
        })
    }

    async fn exchange(&mut self, request: &[u8]) -> Result<Outcome, String> {
        let mut frame = Vec::with_capacity(2 + self.uid.len() + request.len());
        frame.push(PUSH);
        frame.push(self.uid.len() as u8);
        frame.extend_from_slice(&self.uid);
        frame.extend_from_slice(request);
        write_frame(&mut self.trigger, &frame).await.map_err(text)?;
        read_frame(&mut self.trigger, &mut self.buffer)
            .await
            .map_err(text)?;
        match self.buffer.as_slice() {
            [PUSHED] => {}
            [BUSY] => return Ok(Outcome::Rejected),
            other => {
                return Err(format!(
                    "push {} failed: {}",
                    self.sequence,
                    String::from_utf8_lossy(other)
                ));
            }
        }
        read_frame(&mut self.target, &mut self.buffer)
            .await
            .map_err(text)?;
        let delivered = self.buffer.len() == self.prefix.len() + request.len()
            && self.buffer.starts_with(&self.prefix)
            && self.buffer.ends_with(request);
        if !delivered {
            return Err(format!(
                "push {} delivered a different frame",
                self.sequence
            ));
        }
        Ok(Outcome::Accepted)
    }
}

impl Client for Pair {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.sequence += 1;
            let sequence = self.sequence;
            let request = payload(sequence, PAYLOAD_BYTES);
            tokio::time::timeout(IO_LIMIT, self.exchange(&request))
                .await
                .map_err(|_| format!("push {sequence} timed out"))?
        })
    }
}

/// 事件体是框架编码的 `SurfacePush`，固定长度 payload 前的字节与 payload 内容无关；
/// 前缀由框架编码器生成一次，编码格式变化时随之变化，每次操作只比字节，不把客户端解码计入吞吐。
fn event_prefix() -> Result<Bytes, String> {
    let sample = SurfacePush {
        payload: Bytes::from(vec![0; PAYLOAD_BYTES]),
    };
    let encoded = kxed::__private::payload_bytes(&sample)
        .map_err(|reject| format!("encode sample event: {reject:?}"))?;
    let tail = encoded
        .len()
        .checked_sub(PAYLOAD_BYTES)
        .filter(|&at| encoded[at..] == sample.payload[..])
        .ok_or("sample event does not end with its payload")?;
    Ok(encoded.slice(..tail))
}
