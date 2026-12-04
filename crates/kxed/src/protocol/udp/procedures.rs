//! 业务 UDP 上的 procedure 适配器：一个数据报一个调用，只承载 `idempotent` 的 procedure。
//! 无票据的数据报按匿名处理，只能调 `public`；客户端按 `corr` 超时重发，服务端在每个监听实例自己的有界窗口内回同一份响应。

use super::Udp;
use crate::AppErr;
use bytes::Bytes;
use kxed_runtime::procedure::{
    CallMeta, CallRequest, Capabilities, Frame, Origin, Session, WireOutput,
};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

const CAPABILITIES: Capabilities = Capabilities::UDP;
/// 已解码的请求至少换到这个回复额度：完整 `ErrorBody` 有 100 字节以上，按入站 3 倍算的小请求会回不出错误。
const REPLY_FLOOR: usize = 256;
const WINDOW: Duration = Duration::from_secs(60);
const WINDOW_ENTRIES: usize = 4096;

/// 实例级幂等窗口：`(来源 IP, corr, procedure 名)` 到已写出的响应，不同 `UdpService` / `TestApp` 实例互不共享。
pub(crate) type Window = Mutex<HashMap<(IpAddr, u64, String), (Instant, Bytes)>>;

pub(crate) fn new_window() -> Arc<Window> {
    Arc::new(Mutex::new(HashMap::new()))
}

#[derive(Deserialize)]
struct Datagram {
    corr: u64,
    name: String,
    #[serde(default)]
    input: Value,
}

const MAX_UDP_REPLY: usize = 65_507;

/// `UdpService::procedures()` 的 handler：解码一个数据报、走 `Session` 的流水线、回一帧。
pub(crate) async fn serve(datagram: Udp, window: Arc<Window>) -> Result<(), AppErr> {
    let Ok(call) = decode(datagram.bytes()) else {
        // 裸数据报不回错误，避免放大。
        return Ok(());
    };
    if kxed_runtime::procedure::find(&call.name).is_some_and(|reg| !reg.descriptor.internal) {
        datagram.reserve_reply_budget(REPLY_FLOOR);
    }
    let peer = datagram.peer_addr().ip();
    let key = (peer, call.corr, call.name.clone());
    if let Some(reply) = cached(&window, &key) {
        datagram.reply_bytes(reply)?;
        return Ok(());
    }
    let session = Session::open(
        datagram.as_ref().clone(),
        Origin::Remote {
            client_ip: Some(peer),
        },
        None,
        CAPABILITIES,
    )?;
    let request = CallRequest::new(call.name, call.input).with_meta(CallMeta {
        transport: "udp",
        ..CallMeta::default()
    });
    let frame = match session.call(request).await {
        Ok(WireOutput::Value(value)) => Frame::Item {
            value,
            seq: 0,
            epoch: None,
        },
        Ok(WireOutput::Stream(_)) => Frame::Error(Box::new(AppErr::new(
            axum::http::StatusCode::BAD_REQUEST,
            "UDP cannot carry a stream",
        ))),
        Err(error) => Frame::Error(Box::new(error)),
    };
    let reply = encode(call.corr, &frame)?;
    remember(&window, key, reply.clone());
    datagram.reply_bytes(reply)?;
    Ok(())
}

fn cached(window: &Window, key: &(IpAddr, u64, String)) -> Option<Bytes> {
    let now = Instant::now();
    let mut guard = window
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match guard.get(key) {
        Some((at, reply)) if now.duration_since(*at) < WINDOW => Some(reply.clone()),
        Some(_) => {
            guard.remove(key);
            None
        }
        None => None,
    }
}

fn remember(window: &Window, key: (IpAddr, u64, String), reply: Bytes) {
    let now = Instant::now();
    let mut guard = window
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.retain(|_, (at, _)| now.duration_since(*at) < WINDOW);
    if guard.len() < WINDOW_ENTRIES {
        guard.insert(key, (now, reply));
    }
}

fn decode(bytes: &Bytes) -> Result<Datagram, AppErr> {
    kxed_core::__private::decode_cbor(bytes)
        .ok_or_else(|| AppErr::bad_request("the UDP datagram is not valid CBOR"))
}

/// 回包的 `payload` 与 `/_rpc/ws` 同源：值本身或完整 `ErrorBody`，由 `REPLY_FLOOR` 保证已注册契约的错误帧放得下。
fn encode(corr: u64, frame: &Frame) -> Result<Bytes, AppErr> {
    let mut body = Map::new();
    body.insert("corr".to_owned(), Value::from(corr));
    body.insert("kind".to_owned(), Value::from(frame.kind()));
    if let Some(payload) = frame.payload() {
        body.insert("payload".to_owned(), payload);
    }
    if let Some(seq) = frame.seq() {
        body.insert("seq".to_owned(), Value::from(seq));
    }
    let out =
        kxed_core::__private::encode_cbor_into(&Value::Object(body), Vec::new(), MAX_UDP_REPLY)
            .map_err(|_| AppErr::internal("the UDP reply exceeds the datagram limit"))?;
    Ok(Bytes::from(out))
}
