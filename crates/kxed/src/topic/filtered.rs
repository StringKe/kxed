//! 装了 `Ws::filter_outbound` 的成员在扇出时单独处理：回调拿到这一帧的 JSON 信封，结果决定写什么、写不写。
//! 本机广播与 N>1 时 Fabric 转来的广播走同一个扇出，所以过滤在每个进程上对本机成员生效。

use super::TopicFanout;
use crate::connection::{validate_binary_frame, Filtered, TopicSink};
use crate::events::{bounded_websocket_text, event_websocket_text};
use crate::protocol::MAX_WEBSOCKET_PAYLOAD;
use kxed_core::WsFrame;
use kxed_runtime::presence::{ClientFrame, FrameSendError, FrameSink};

pub(crate) enum FilteredSend {
    Unfiltered,
    /// 回调丢弃、panic，或改写后的帧超出 wire 上限：不算送达，也不算被拒。
    Skipped,
    Sent(Result<(), FrameSendError>),
}

pub(crate) fn send_filtered(
    topics: &TopicFanout,
    topic: &str,
    sink: &TopicSink,
    frame: &ClientFrame,
) -> FilteredSend {
    if !sink.filter.is_installed() {
        return FilteredSend::Unfiltered;
    }
    let Ok(text) = event_websocket_text(frame) else {
        topics.record_wire_drop();
        return FilteredSend::Skipped;
    };
    let Some(filtered) = sink.filter.apply(topic, &text) else {
        return FilteredSend::Unfiltered;
    };
    let outbound = match filtered {
        Filtered::Write(outbound) => outbound,
        Filtered::Dropped => return FilteredSend::Skipped,
        Filtered::Panicked => {
            topics.record_filter_panic();
            return FilteredSend::Skipped;
        }
    };
    if sink.sender.is_closed() {
        return FilteredSend::Sent(Err(FrameSendError::Closed));
    }
    let sent = match outbound {
        WsFrame::Text(text) => match bounded_websocket_text(text) {
            Ok(text) => sink.sender.try_send_local_websocket_text(text),
            Err(_) => return wire_drop(topics),
        },
        WsFrame::Binary(bytes) => {
            let frame = ClientFrame::Bytes(bytes);
            match validate_binary_frame(&frame) {
                Ok(len) if len <= MAX_WEBSOCKET_PAYLOAD => sink.sender.try_send(frame, len),
                _ => return wire_drop(topics),
            }
        }
    };
    FilteredSend::Sent(sent)
}

fn wire_drop(topics: &TopicFanout) -> FilteredSend {
    topics.record_wire_drop();
    FilteredSend::Skipped
}
