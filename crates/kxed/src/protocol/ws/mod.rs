mod runtime;

pub(crate) use runtime::mount_ws_routes;
pub(crate) const MAX_WEBSOCKET_PAYLOAD: usize = 64 * 1024;

use crate::{
    event_json_reject, event_json_result, validated_websocket_text, Event, EventJsonError, Reject,
};
use kxed_core::ConnectionSink;

/// `Ws` 与 `WsFrame` 由 kxed-core 拥有：只依赖 kernel 的 plugin 也能写出完整的
/// WebSocket handler，写入面走 `Ws` 自带的 `ConnectionSink`。
pub use kxed_core::{Ws, WsFrame};

/// `Event` 属于 capability crate，进不了 kernel 的 `Ws`：facade 用扩展 trait 补回
/// 类型化 Event 发送，编码与超限判定沿用 `ConnCtx::send` 的同一条 WebSocket 路径。
pub trait WsExt {
    fn send<E: Event>(&self, event: E) -> std::result::Result<(), Reject>;
}

impl WsExt for Ws {
    fn send<E: Event>(&self, event: E) -> std::result::Result<(), Reject> {
        let sink: &dyn ConnectionSink = self.sink().as_ref();
        // 先判 termination：连接已关时不为一次注定丢弃的编码付出代价。
        if sink.is_terminated() {
            return Err(Reject::Closed);
        }
        let json = event_json_result(E::KIND, &event).map_err(EventJsonError::reject)?;
        let text = validated_websocket_text(json, || {}).map_err(event_json_reject)?;
        sink.send_text(text.as_str().to_owned())
    }
}
