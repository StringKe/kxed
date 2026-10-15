//! 多进程用例用的实时面：一个聊天室 WebSocket、一条不排除任何人的广播路由与按 uid 断开的路由。

use kxed::http::Router;
use kxed::net::CloseReason;
use kxed::prelude::*;

pub(crate) const ROOM: &str = "rooms.lobby";

#[event]
pub struct Said {
    pub text: String,
}

pub(crate) fn install(app: App) -> App {
    app.channel("rooms.{room}", |_, _| async { Ok(true) })
        .routes(routes)
}

fn routes(router: &mut Router) {
    router.group("/realtime", |realtime| {
        realtime
            .ws("/chat", chat)
            .route("/say/{text}", post(say))
            .route("/disconnect/{uid}", post(disconnect));
    });
}

/// 第一帧是要绑定的 uid，空串表示不绑定；之后每一帧都广播给聊天室里除自己以外的连接。
async fn chat(mut socket: Ws) -> Result<(), AppErr> {
    let Some(WsFrame::Text(uid)) = socket.recv().await? else {
        return Ok(());
    };
    if !uid.is_empty() {
        socket.bind(uid.as_str())?;
    }
    socket.subscribe(ROOM).await?;
    socket.send_text_wait("joined").await?;
    while let Some(frame) = socket.recv().await? {
        if let WsFrame::Text(text) = frame {
            let said = Said {
                text: text.as_str().to_owned(),
            };
            socket
                .broadcast(ROOM, said)
                .except(socket.connection_id())
                .await?;
        }
    }
    Ok(())
}

async fn say(ctx: AppCtx, Path(text): Path<String>) -> Result<StatusCode, AppErr> {
    ctx.broadcast(ROOM, Said { text }).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn disconnect(ctx: AppCtx, Path(uid): Path<String>) -> Result<String, AppErr> {
    let closed = ctx.disconnect_user(uid, CloseReason::Unauthorized)?;
    Ok(closed.to_string())
}
