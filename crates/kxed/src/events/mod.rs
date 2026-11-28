use crate::connection::{validate_binary_frame, ConnectionWire};
use crate::protocol;
use crate::runtime::Runtime;
use crate::throttle::Throttle;
use crate::topic::{send_filtered, FilteredSend, TopicFanout, TopicSnapshot};
use axum::extract::ws::Utf8Bytes;
use bytes::Bytes;
use kxed_core::{CallFailure, PushError};
use kxed_runtime::event::{
    __event_codec, encode_event, event_json_from_parts, event_json_result, Event, EventJsonError,
};
use kxed_runtime::fabric::{Reject, Uid, KIND_BROADCAST_EVENT, KIND_CONNECTION_EVENT};
use kxed_runtime::presence::{
    BroadcastError, ClientFrame, FrameJsonError, FrameSendError, FrameSink,
};
use std::sync::Arc;
use std::sync::OnceLock;

mod contract;
pub(crate) use contract::broadcast_named;

pub(crate) fn event_frame<E: Event>(event: &E) -> std::result::Result<ClientFrame, Reject> {
    let body = encode_event(event, kxed_runtime::fabric::MAX_PAYLOAD)?;
    Ok(ClientFrame::event(__event_codec(E::NAME), body))
}

pub(crate) fn websocket_event_frame<E: Event>(
    event: &E,
) -> std::result::Result<ClientFrame, Reject> {
    let body = encode_event(event, kxed_runtime::fabric::MAX_PAYLOAD)?;
    let codec = __event_codec(E::NAME);
    // JSON 超限退回与 `event_frame` 相同的帧，只跳过 WebSocket sink；编码失败在任何投递之前整体返回。
    Ok(match event_json_result(E::NAME, event) {
        Ok(websocket) => ClientFrame::event_with_websocket(codec, body, websocket),
        Err(EventJsonError::Encode) => return Err(Reject::Encode),
        Err(_) => ClientFrame::event(codec, body),
    })
}

pub(crate) fn event_json_bytes(frame: &ClientFrame) -> std::result::Result<Bytes, FrameJsonError> {
    frame.websocket_bytes(|codec, body| {
        event_json_from_parts(codec, body).map_err(map_event_json_error)
    })
}

pub(crate) fn event_websocket_text(
    frame: &ClientFrame,
) -> std::result::Result<Utf8Bytes, FrameJsonError> {
    frame.websocket_text(|| {
        let json = event_json_bytes(frame)?;
        validated_websocket_text(json, || record_event_utf8_validation(frame))
    })
}

pub(crate) fn validated_websocket_text(
    json: Bytes,
    on_validation: impl FnOnce(),
) -> std::result::Result<Utf8Bytes, FrameJsonError> {
    if json.len() > protocol::MAX_WEBSOCKET_PAYLOAD {
        return Err(FrameJsonError::TooLarge);
    }
    on_validation();
    Utf8Bytes::try_from(json).map_err(|_| FrameJsonError::Encode)
}

/// 已是 `Utf8Bytes` 的文本只剩帧长上限要判。
pub(crate) fn bounded_websocket_text(text: Utf8Bytes) -> std::result::Result<Utf8Bytes, Reject> {
    if text.len() > protocol::MAX_WEBSOCKET_PAYLOAD {
        return Err(Reject::TooLarge);
    }
    Ok(text)
}

#[inline]
fn record_event_utf8_validation(_frame: &ClientFrame) {
    #[cfg(test)]
    if matches!(_frame, ClientFrame::Event { codec, .. } if *codec == UTF8_PROBE_CODEC) {
        UTF8_PROBE_VALIDATIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(test)]
pub(crate) const UTF8_PROBE_CODEC: [u8; 16] = [0xa5; 16];
#[cfg(test)]
pub(crate) static UTF8_PROBE_VALIDATIONS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

pub(crate) fn event_json_reject(error: FrameJsonError) -> Reject {
    error.reject()
}

pub(crate) fn event_json_category(error: FrameJsonError) -> &'static str {
    match error {
        FrameJsonError::MissingCodec => "missing_codec",
        FrameJsonError::Decode => "decode",
        FrameJsonError::Encode => "encode",
        FrameJsonError::TooLarge => "too_large",
    }
}

fn map_event_json_error(error: EventJsonError) -> FrameJsonError {
    match error {
        EventJsonError::MissingCodec => FrameJsonError::MissingCodec,
        EventJsonError::Decode => FrameJsonError::Decode,
        EventJsonError::Encode => FrameJsonError::Encode,
        EventJsonError::TooLarge => FrameJsonError::TooLarge,
        _ => FrameJsonError::Decode,
    }
}

/// 编码在返回的 future 之外完成：future 只持有 runtime 与已编码的帧，不借用调用方的事件。
/// 离线是推送最常见的结局而不是故障，`NoRoute` 转成 `Ok(false)`，handler 里的 `?` 不会把它变成 404。
pub(crate) fn push_with_runtime<E: Event>(
    runtime: std::result::Result<Arc<Runtime>, Reject>,
    uid: Uid,
    event: &E,
) -> impl std::future::Future<Output = std::result::Result<bool, PushError>> + Send + 'static {
    let prepared = runtime.and_then(|runtime| {
        if !runtime.is_operational() {
            return Err(Reject::Closed);
        }
        let ClientFrame::Event { codec, body, .. } = event_frame(event)? else {
            unreachable!();
        };
        Ok((runtime, codec, body))
    });
    #[cfg(feature = "testing")]
    let name = E::NAME;
    async move {
        let (runtime, codec, body) = prepared?;
        #[cfg(feature = "testing")]
        let recorded = (uid.clone(), body.clone());
        let online = match runtime
            .fabric
            .push_user(uid, KIND_CONNECTION_EVENT, codec, body)
            .await
            .map_err(kxed_runtime::presence::push_error)
        {
            Ok(()) => true,
            Err(PushError::Rejected(Reject::NoRoute)) => false,
            Err(error) => return Err(error),
        };
        #[cfg(feature = "testing")]
        crate::testing::record_push(&recorded.0, name, &recorded.1);
        Ok(online)
    }
}

#[cfg(test)]
pub(crate) fn broadcast_with_runtime<E: Event>(
    runtime: &Arc<Runtime>,
    topic: &str,
    event: &E,
) -> std::result::Result<(), BroadcastError> {
    broadcast_except_with_runtime(runtime, topic, event, None)
}

/// `except` 只跳过本进程扇出里的这条连接，跨进程 tell 不带它。
pub(crate) fn broadcast_except_with_runtime<E: Event>(
    runtime: &Arc<Runtime>,
    topic: &str,
    event: &E,
    except: Option<u64>,
) -> std::result::Result<(), BroadcastError> {
    let connections = checked_snapshot(runtime, topic)?;
    // WebSocket JSON 超限只降级 WebSocket sink，binary 本机成员与跨节点 fan-out 照常投递。
    let frame = if connections.has_websocket() {
        websocket_event_frame(event)?
    } else {
        event_frame(event)?
    };
    fanout_frame(runtime, topic, connections, frame, except, Some(E::NAME))
}

fn checked_snapshot(
    runtime: &Arc<Runtime>,
    topic: &str,
) -> std::result::Result<TopicSnapshot, BroadcastError> {
    if !runtime.is_operational() {
        return Err(Reject::Closed.into());
    }
    if topic.len() > u16::MAX as usize {
        return Err(Reject::TooLarge.into());
    }
    Ok(runtime.topics.snapshot(topic))
}

fn fanout_frame(
    runtime: &Arc<Runtime>,
    topic: &str,
    connections: TopicSnapshot,
    frame: ClientFrame,
    except: Option<u64>,
    record: Option<&'static str>,
) -> std::result::Result<(), BroadcastError> {
    #[cfg(not(feature = "testing"))]
    let _ = record;
    let destination = connections.destination(topic);
    let (local, local_delivered) =
        fanout_connections(&runtime.topics, topic, connections, frame.clone(), except);
    let ClientFrame::Event { codec, body, .. } = frame else {
        unreachable!();
    };
    #[cfg(feature = "testing")]
    let recorded = body.clone();
    let (remote_delivered, remote_missed, remote_rejected) = match runtime
        .fabric
        .tell_topic_counted(destination, KIND_BROADCAST_EVENT, codec, body)
    {
        Ok((delivered, missed)) => (delivered, missed, None),
        Err(reject) => (0, None, Some(reject)),
    };
    let failure = remote_rejected.or(local.err()).or(remote_missed);
    match failure {
        None => {}
        Some(reject) if local_delivered + remote_delivered > 0 => {
            // 远端有 peer 没入队时 Fabric 已经计过一次，这里只补本机连接被拒的部分投递。
            if remote_rejected.is_none() && remote_missed.is_none() {
                runtime.fabric.metrics().record_topic_partial_busy();
            }
            if partial_warn_due() {
                tracing::warn!(
                    topic,
                    reason = CallFailure::code(&reject),
                    delivered = local_delivered + remote_delivered,
                    "broadcast was partially delivered; members whose send queue was full or whose process was unreachable missed this event"
                );
            }
        }
        Some(reject) => return Err(BroadcastError::Rejected(reject)),
    }
    #[cfg(feature = "testing")]
    if let Some(name) = record {
        crate::testing::record_broadcast(topic, name, &recorded);
    }
    Ok(())
}

/// 一条慢连接会让之后每次广播都部分投递，全进程每 10 秒只写一条 warn，次数看 `kxed_topic_partial_busy_total`。
#[cfg(not(kxed_loom))]
fn partial_warn_due() -> bool {
    static LAST: OnceLock<Throttle> = OnceLock::new();
    LAST.get_or_init(|| Throttle::new(10)).due_now()
}

/// loom 构建不经过进程级限频：限频器装在 static 里，loom 的原子不能跨模型执行复用。
#[cfg(kxed_loom)]
fn partial_warn_due() -> bool {
    false
}

pub(crate) fn fanout_local(
    topics: &TopicFanout,
    topic: &str,
    frame: ClientFrame,
) -> std::result::Result<(), Reject> {
    let connections = topics.snapshot(topic);
    fanout_connections(topics, topic, connections, frame, None).0
}

/// topic 广播给 WebSocket 成员的信封在末尾多带 `"topic"`，订阅了多个频道的客户端据此分辨来源。
/// JSON 取不到时原帧照常进入后面的 wire 校验，由它给出拒绝原因。
fn with_topic(topic: &str, frame: ClientFrame) -> ClientFrame {
    let ClientFrame::Event { codec, body, .. } = &frame else {
        return frame;
    };
    let Ok(json) = event_json_bytes(&frame) else {
        return frame;
    };
    let (Some(open), Ok(name)) = (json.strip_suffix(b"}"), serde_json::to_vec(topic)) else {
        return frame;
    };
    let tagged = [open, b",\"topic\":", &name, b"}"].concat();
    ClientFrame::event_with_websocket(*codec, body.clone(), tagged.into())
}

/// 返回本机 fan-out 的结局与 `try_send` 成功的 sink 数：有 sink 接纳时调用方按部分投递返回 `Ok` 并计数。
fn fanout_connections(
    topics: &TopicFanout,
    topic: &str,
    snapshot: TopicSnapshot,
    frame: ClientFrame,
    except: Option<u64>,
) -> (std::result::Result<(), Reject>, usize) {
    let binary_wire_bytes = match validate_binary_frame(&frame) {
        Ok(bytes) => bytes,
        Err(reject) => return (Err(reject), 0),
    };
    let frame = if snapshot.has_websocket() {
        with_topic(topic, frame)
    } else {
        frame
    };
    let websocket_wire_bytes = snapshot
        .has_websocket()
        .then(|| ConnectionWire::WebSocket.validate(&frame));
    let mut busy = false;
    let mut delivered = 0usize;
    let mut rejected = None;
    let mut closed = Vec::new();
    let mut frame = Some(frame);
    let mut sinks = snapshot.connections().iter().peekable();
    while let Some((id, sink)) = sinks.next() {
        if Some(*id) == except {
            continue;
        }
        let admitted = match sink.wire {
            ConnectionWire::Binary => Ok(binary_wire_bytes),
            ConnectionWire::WebSocket => websocket_wire_bytes.unwrap_or(Ok(binary_wire_bytes)),
        };
        // 该 wire 无法表示这一帧时只跳过对应 sink，其余成员照常收到。
        let wire_bytes = match admitted {
            Ok(wire_bytes) => wire_bytes,
            Err(reject) => {
                topics.record_wire_drop();
                rejected = Some(reject);
                continue;
            }
        };
        let source = frame.as_ref().expect("topic frame is available");
        let sent = match send_filtered(topics, topic, sink, source) {
            FilteredSend::Skipped => continue,
            FilteredSend::Sent(sent) => sent,
            FilteredSend::Unfiltered => {
                let outbound = if sinks.peek().is_none() {
                    frame.take().expect("topic frame is available")
                } else {
                    source.clone()
                };
                sink.sender.try_send(outbound, wire_bytes)
            }
        };
        match sent {
            Ok(()) => delivered += 1,
            Err(FrameSendError::Full) => busy = true,
            Err(FrameSendError::Closed) => closed.push(*id),
        }
    }
    if !closed.is_empty() {
        topics.prune_closed(topic, &closed);
    }
    let outcome = match (rejected, busy) {
        (Some(reject), _) => Err(reject),
        (None, true) => Err(Reject::Busy),
        (None, false) => Ok(()),
    };
    (outcome, delivered)
}
