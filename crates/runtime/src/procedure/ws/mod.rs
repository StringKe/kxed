//! procedure 的 WebSocket 适配器：`/_rpc/ws` 上一条连接复用多个 `corr`，上行是 `call`、`cancel` 与 `auth`，下行沿用 procedure 的 `item`、`error`、`done` 帧，请求了 `ack_open` 的流另有一帧 `open`。授权、校验、限流、幂等与流复查都在 `execute` 流水线里。

mod frames;
mod session;

use axum::response::IntoResponse;
use kxed_core::WsRoutes;
use kxed_core::plugin::PluginResult;

pub use frames::encode_value;
pub use session::CAPABILITIES;

pub(crate) fn mount(routes: &WsRoutes) -> PluginResult {
    routes.ws_with_protocols_and_get(
        crate::procedure::RPC_WS_PATH,
        &["kxed-rpc"],
        |socket| session::serve(socket, CAPABILITIES),
        |_request| async move {
            (
                axum::http::StatusCode::UPGRADE_REQUIRED,
                "WebSocket upgrade required",
            )
                .into_response()
        },
    )
}
