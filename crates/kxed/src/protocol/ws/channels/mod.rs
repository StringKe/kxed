//! 客户端订阅协议：浏览器发 `subscribe`、`unsubscribe` 控制帧，服务端按 `App::channel` 的规则判定后加入 topic，
//! 之后 `broadcast` 到这个 topic 的 Event 以 `{"kind","body","topic"}` 送达；`whisper` 转给同 topic 的其他连接。
//! 帧格式与 JS 客户端见同目录 README。

mod app;
mod frames;
mod presence;
mod whisper;

pub(crate) use presence::PresenceFrames;

#[cfg(feature = "fuzz")]
pub(crate) use frames::fuzz_request;

use crate::protocol::http::revalidation::{idle_ticks, Credential};
use crate::{AppCtx, AppErr};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use frames::{Reply, Request};
use futures_util::future::BoxFuture;
use kxed_core::{Reject, Ws};
use std::collections::HashSet;
use whisper::WhisperRate;

const CLIENT_SCRIPT: &str = include_str!("client.js");

/// channels 协议的 WebSocket handler：`App::new().ws("/ws", kxed::net::channels())`。
/// 连接只做订阅、退订与 whisper 转发，业务上行消息走普通 `Ws` handler 或 HTTP。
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
    // 按 `Identity::uid` 登记让撤销全部凭据与 `disconnect_user` 立即关掉连接；登记不上就不提供服务。
    // 登出、按会话撤销与闲置到期分不出是哪条连接，靠下面每个间隔一次的复查发现。
    if let Some(identity) = ws.identity() {
        ws.bind(identity.uid())?;
    }
    let mut credential = Credential::of(AsRef::<AppCtx>::as_ref(&ws));
    let mut idle = idle_ticks(credential.as_ref());
    let mut topics = HashSet::new();
    let mut whispers = WhisperRate::default();
    loop {
        tokio::select! {
            frame = ws.recv() => {
                let Some(frame) = frame? else {
                    return Ok(());
                };
                let reply = match Request::parse(&frame) {
                    Some(request) => handle(&ws, &mut topics, &mut whispers, request).await,
                    None => Some(Reply::Error {
                        error: "bad_frame".to_owned(),
                    }),
                };
                let Some(reply) = reply else {
                    continue;
                };
                // 应答排不进出站队列时连接已经跟不上，关闭后客户端重连并重新订阅。
                match ws.send_text_wait(reply.text()).await {
                    Ok(()) => {}
                    Err(Reject::Closed) => return Ok(()),
                    Err(reject) => return Err(AppErr::from(reject)),
                }
            }
            _ = idle.tick(), if credential.is_some() => {
                let Some(credential) = credential.as_mut() else {
                    continue;
                };
                if let Err(error) = credential.refresh().await {
                    return farewell(&ws, &topics, &error).await;
                }
            }
        }
    }
}

/// 先退出全部 topic 并解除登记，告别帧之后不会再有广播；身份失效时发 `unauthorized` 帧，客户端据此转去登录而不重连，
/// 认证存储连续 `UNAVAILABLE_GRACE_CHECKS` 次不可用时直接关闭，客户端按退避重连后由准入重新认证。
async fn farewell(ws: &Ws, topics: &HashSet<String>, error: &AppErr) -> Result<(), AppErr> {
    for topic in topics {
        let _ = ws.leave(topic);
    }
    let _ = ws.unbind();
    if error.status() == StatusCode::UNAUTHORIZED {
        let _ = ws.send_text_wait(Reply::Unauthorized.text()).await;
    }
    Ok(())
}

/// whisper 成功时没有应答，返回 `None`。
async fn handle(
    ws: &Ws,
    topics: &mut HashSet<String>,
    whispers: &mut WhisperRate,
    request: Request,
) -> Option<Reply> {
    Some(match request {
        Request::Subscribe { topic, resume } => match presence::subscribe(ws, &topic).await {
            Ok(()) => {
                topics.insert(topic.clone());
                if resume {
                    Reply::Resumed {
                        topic,
                        lagged: true,
                    }
                } else {
                    Reply::Subscribed { topic }
                }
            }
            Err(error) => Reply::Denied {
                status: error.status().as_u16(),
                error: error.code().unwrap_or("channel_denied").to_owned(),
                topic,
                event: None,
            },
        },
        Request::Unsubscribe { topic } => {
            let _ = ws.leave(&topic);
            topics.remove(&topic);
            Reply::Unsubscribed { topic }
        }
        Request::Whisper { topic, event, data } => {
            return whisper::forward(ws, topics, whispers, topic, event, data).await;
        }
    })
}
