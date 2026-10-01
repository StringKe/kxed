use crate::protocol;
use crate::{
    __event_codec, event_json_from_parts, event_json_result, event_postcard_bytes,
    validate_binary_frame, Bytes, ClientFrame, ConnectionWire, Dest, Event, EventJsonError, Reject,
    Runtime, TopicFanout, TopicSnapshot, Uid, KIND_BROADCAST_EVENT, KIND_CONNECTION_EVENT,
};
use axum::extract::ws::Utf8Bytes;
use kxed_presence::{EventJsonError as PresenceEventJsonError, FrameSendError, FrameSink};
use std::sync::Arc;

pub(crate) fn event_frame<E: Event>(event: &E) -> std::result::Result<ClientFrame, Reject> {
    let body = event_postcard_bytes(event, kxed_fabric::MAX_PAYLOAD)?;
    Ok(ClientFrame::event(__event_codec(E::IDENTITY), body))
}

pub(crate) fn websocket_event_frame<E: Event>(
    event: &E,
) -> std::result::Result<ClientFrame, Reject> {
    let body = event_postcard_bytes(event, kxed_fabric::MAX_PAYLOAD)?;
    let codec = __event_codec(E::IDENTITY);
    // JSON 超限退回与 `event_frame` 相同的帧，只跳过 WebSocket sink；编码失败在任何投递之前整体返回。
    Ok(match event_json_result(E::KIND, event) {
        Ok(websocket) => ClientFrame::event_with_websocket(codec, body, websocket),
        Err(EventJsonError::Encode) => return Err(Reject::Encode),
        Err(_) => ClientFrame::event(codec, body),
    })
}

pub(crate) fn event_json_bytes(
    frame: &ClientFrame,
) -> std::result::Result<Bytes, PresenceEventJsonError> {
    frame.websocket_bytes(|codec, body| {
        event_json_from_parts(codec, body).map_err(map_event_json_error)
    })
}

pub(crate) fn event_websocket_text(
    frame: &ClientFrame,
) -> std::result::Result<Utf8Bytes, PresenceEventJsonError> {
    frame.websocket_text(|| {
        let json = event_json_bytes(frame)?;
        validated_websocket_text(json, || record_event_utf8_validation(frame))
    })
}

pub(crate) fn validated_websocket_text(
    json: Bytes,
    on_validation: impl FnOnce(),
) -> std::result::Result<Utf8Bytes, PresenceEventJsonError> {
    if json.len() > protocol::MAX_WEBSOCKET_PAYLOAD {
        return Err(PresenceEventJsonError::TooLarge);
    }
    on_validation();
    Utf8Bytes::try_from(json).map_err(|_| PresenceEventJsonError::Encode)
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

pub(crate) fn event_json_reject(error: PresenceEventJsonError) -> Reject {
    error.reject()
}

pub(crate) fn event_json_category(error: PresenceEventJsonError) -> &'static str {
    match error {
        PresenceEventJsonError::MissingCodec => "missing_codec",
        PresenceEventJsonError::Decode => "decode",
        PresenceEventJsonError::Encode => "encode",
        PresenceEventJsonError::TooLarge => "too_large",
    }
}

fn map_event_json_error(error: EventJsonError) -> PresenceEventJsonError {
    match error {
        EventJsonError::MissingCodec => PresenceEventJsonError::MissingCodec,
        EventJsonError::Decode => PresenceEventJsonError::Decode,
        EventJsonError::Encode => PresenceEventJsonError::Encode,
        EventJsonError::TooLarge => PresenceEventJsonError::TooLarge,
    }
}

pub(crate) fn push_with_runtime<E: Event>(
    runtime: &Arc<Runtime>,
    uid: &Uid,
    event: &E,
) -> std::result::Result<(), Reject> {
    if !runtime.is_operational() {
        return Err(Reject::Closed);
    }
    let ClientFrame::Event { codec, body, .. } = event_frame(event)? else {
        unreachable!();
    };
    runtime
        .fabric
        .tell_tagged(Dest::User(uid.clone()), KIND_CONNECTION_EVENT, codec, body)
}

pub(crate) fn broadcast_with_runtime<E: Event>(
    runtime: &Arc<Runtime>,
    topic: &str,
    event: &E,
) -> std::result::Result<(), Reject> {
    if !runtime.is_operational() {
        return Err(Reject::Closed);
    }
    if topic.len() > u16::MAX as usize {
        return Err(Reject::TooLarge);
    }
    let connections = runtime.topics.snapshot(topic);
    // WebSocket JSON 超限只降级 WebSocket sink，binary 本机成员与跨节点 fan-out 照常投递。
    let frame = if connections.has_websocket() {
        websocket_event_frame(event)?
    } else {
        event_frame(event)?
    };
    let destination = connections.destination(topic);
    let local = fanout_connections(&runtime.topics, topic, connections, frame.clone());
    let ClientFrame::Event { codec, body, .. } = frame else {
        unreachable!();
    };
    let remote =
        runtime
            .fabric
            .tell_tagged(Dest::Topic(destination), KIND_BROADCAST_EVENT, codec, body);
    if remote.is_ok() && matches!(local, Err(Reject::Busy)) {
        runtime.fabric.metrics().record_topic_partial_busy();
    }
    remote.and(local)
}

pub(crate) fn fanout_local(
    topics: &TopicFanout,
    topic: &str,
    frame: ClientFrame,
) -> std::result::Result<(), Reject> {
    let connections = topics.snapshot(topic);
    fanout_connections(topics, topic, connections, frame)
}

fn fanout_connections(
    topics: &TopicFanout,
    topic: &str,
    snapshot: TopicSnapshot,
    frame: ClientFrame,
) -> std::result::Result<(), Reject> {
    let binary_wire_bytes = validate_binary_frame(&frame)?;
    let websocket_wire_bytes = snapshot
        .has_websocket()
        .then(|| ConnectionWire::WebSocket.validate(&frame));
    let mut busy = false;
    let mut rejected = None;
    let mut closed = Vec::new();
    let mut frame = Some(frame);
    let mut sinks = snapshot.connections().iter().peekable();
    while let Some((id, sink)) = sinks.next() {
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
        let outbound = if sinks.peek().is_none() {
            frame.take().expect("topic frame is available")
        } else {
            source.clone()
        };
        match sink.sender.try_send(outbound, wire_bytes) {
            Ok(()) => {}
            Err(FrameSendError::Full) => busy = true,
            Err(FrameSendError::Closed) => closed.push(*id),
        }
    }
    if !closed.is_empty() {
        topics.prune_closed(topic, &closed);
    }
    match (rejected, busy) {
        (Some(reject), _) => Err(reject),
        (None, true) => Err(Reject::Busy),
        (None, false) => Ok(()),
    }
}
