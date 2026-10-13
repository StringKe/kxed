//! 客户端订阅协议：浏览器发 `subscribe`、`unsubscribe` 控制帧，服务端按 `App::channel` 的规则判定后加入 topic，
//! 之后 `broadcast` 到这个 topic 的 Event 以 `{"kind","body","topic"}` 送达。帧格式与 JS 客户端见同目录 README。

mod app;
mod frames;

#[cfg(feature = "fuzz")]
pub(crate) use frames::fuzz_request;

use crate::AppErr;
use axum::http::header;
use axum::response::IntoResponse;
use frames::{Reply, Request};
use futures_util::future::BoxFuture;
use kxed_core::{Reject, Ws};

const CLIENT_SCRIPT: &str = include_str!("client.js");

/// channels 协议的 WebSocket handler：`App::new().ws("/ws", kxed::net::channels())`。
/// 连接只做订阅与退订，业务上行消息走普通 `Ws` handler 或 HTTP。
pub fn channels(
) -> impl Fn(Ws) -> BoxFuture<'static, Result<(), AppErr>> + Clone + Send + Sync + 'static {
    |ws| Box::pin(serve(ws))
}

/// 浏览器客户端脚本，挂到任意 GET 路由：`router.route("/kxed/channels.js", get(kxed::net::channels_script))`。
pub async fn channels_script() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        CLIENT_SCRIPT,
    )
}

async fn serve(mut ws: Ws) -> Result<(), AppErr> {
    // 这个 handler 只收控制帧、不做身份检查，撤销只能靠 `disconnect_user` 关掉它，所以带身份的连接按 subject 登记；
    // 登记不上就不提供服务，不留一条撤销够不着的连接。
    if let Some(identity) = ws.identity() {
        ws.bind(identity.subject())?;
    }
    while let Some(frame) = ws.recv().await? {
        let reply = match Request::parse(&frame) {
            Some(request) => handle(&ws, request).await,
            None => Reply::Error {
                error: "bad_frame".to_owned(),
            },
        };
        // 应答排不进出站队列时连接已经跟不上，关闭后客户端重连并重新订阅。
        match ws.send_text_wait(reply.text()).await {
            Ok(()) => {}
            Err(Reject::Closed) => return Ok(()),
            Err(reject) => return Err(AppErr::from(reject)),
        }
    }
    Ok(())
}

async fn handle(ws: &Ws, request: Request) -> Reply {
    match request {
        Request::Subscribe { topic, resume } => match ws.subscribe(&topic).await {
            Ok(()) if resume => Reply::Resumed {
                topic,
                lagged: true,
            },
            Ok(()) => Reply::Subscribed { topic },
            Err(error) => Reply::Denied {
                status: error.status().as_u16(),
                error: error.code().unwrap_or("channel_denied").to_owned(),
                topic,
            },
        },
        Request::Unsubscribe { topic } => {
            let _ = ws.leave(&topic);
            Reply::Unsubscribed { topic }
        }
    }
}
