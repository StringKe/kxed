use kxed::axum::http::StatusCode;
use kxed::prelude::*;
use kxed::sse::{Sse, TopicStream};

#[event]
pub(crate) struct Announcement {
    room: String,
    text: String,
}

#[derive(Deserialize)]
pub(crate) struct AnnounceRequest {
    text: String,
}

/// 订阅房间 topic：发到这个 topic 的 broadcast 以与 WebSocket 帧相同的 JSON 作为 `data` 发出，
/// 停机时先发 `kxed.drain` 帧再结束响应，浏览器的 `EventSource` 按 `retry` 重连到其他进程。
pub(crate) async fn events(
    ctx: AppCtx,
    Path(room): Path<String>,
) -> Result<Sse<TopicStream>, AppErr> {
    Ok(Sse::from_topic(&ctx, &topic(&room))?)
}

pub(crate) async fn announce(
    ctx: AppCtx,
    Path(room): Path<String>,
    Json(request): Json<AnnounceRequest>,
) -> Result<StatusCode, AppErr> {
    let topic = topic(&room);
    ctx.broadcast(
        &topic,
        Announcement {
            room,
            text: request.text,
        },
    )?;
    Ok(StatusCode::ACCEPTED)
}

fn topic(room: &str) -> String {
    format!("room:{room}")
}
