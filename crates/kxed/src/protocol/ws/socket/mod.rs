//! 事件式 WebSocket 的 relay 通道：浏览器在登记的 topic 模式上发事件，服务端校验 topic 与限速后转给同 topic 的其他连接。
//! 业务动作与推送写成 procedure，经 `/_rpc` 与 `/_rpc/ws` 调用；本通道只做纯透传，不带身份与校验。

mod app;
mod conn;
mod dispatch;
mod extract;
mod frames;
mod join;
mod relay;

pub use conn::Conn;
pub use dispatch::Route;
pub use extract::{EventCx, FromConn, Msg, Topic};

#[cfg(feature = "fuzz")]
pub(crate) use frames::fuzz_request;

use crate::AppErr;
use dispatch::Routes;
use frames::{Reply, Request};
use futures_util::future::BoxFuture;
use kxed_core::stream_guard::{idle_ticks, Credential, REVALIDATE_INTERVAL};
use kxed_core::{Reject, Ws, WsFrame};
use kxed_runtime::event::Event;
use parking_lot::Mutex;
use relay::{Allowed, TopicRate};
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::sync::Arc;

/// 路由表：`Socket::new().relay::<Typing>("room.{id}")`，经 `App::socket` 挂载，连接准入、配额与排空沿用 `Ws` 的路径。
/// 同名事件与非法模式是启动期的编程错误：`App::socket` 把它们记进启动错误，`start` 失败并给出原因。
#[derive(Default)]
pub struct Socket {
    routes: Routes,
    relays: HashMap<&'static str, Arc<Mutex<Allowed>>>,
    relay_rates: Arc<TopicRate>,
    errors: Vec<String>,
}

impl Socket {
    pub fn new() -> Self {
        Self::default()
    }

    /// 浏览器在匹配 `pattern`（写法同 topic 路由，同一个 `E` 可多次调用）的 topic 上发的 `E`，校验后转给同 topic 的其他连接，要求本连接已订阅；其他 topic 403 `relay_not_allowed`。
    /// 每连接每秒 10 次尝试、每 topic 每秒 50 帧、body 至多 4 KiB。转发的是客户端原样给的 `E`，没有发送者标记，不可信；
    /// 要附带身份或需要校验的事件写成普通 procedure。
    pub fn relay<E>(mut self, pattern: &str) -> Self
    where
        E: Event + DeserializeOwned,
    {
        let allowed = match self.relays.get(E::NAME) {
            Some(allowed) => allowed.clone(),
            None => {
                let allowed = Arc::new(Mutex::new(Allowed::default()));
                let route = relay::route::<E>(allowed.clone(), self.relay_rates.clone());
                if let Err(error) = self.routes.insert(E::NAME, route) {
                    self.errors.push(error);
                    return self;
                }
                self.relays.insert(E::NAME, allowed.clone());
                allowed
            }
        };
        if let Err(error) = allowed.lock().insert(pattern) {
            self.errors.push(error);
        }
        self
    }

    /// 变成 `App::ws` 接受的 handler。构造时记下的错误只有 `App::socket` 能报告给 `start`，直接用这个入口时 panic。
    pub fn into_handler(
        self,
    ) -> impl Fn(Ws) -> BoxFuture<'static, Result<(), AppErr>> + Send + Sync + 'static {
        assert!(self.errors.is_empty(), "{}", self.errors.join("; "));
        let socket = Arc::new(self);
        move |ws| Box::pin(serve(socket.clone(), ws))
    }
}

async fn serve(socket: Arc<Socket>, mut ws: Ws) -> Result<(), AppErr> {
    // 消息很密的连接不必每帧都读认证存储；登出与撤销最迟在一个间隔内生效。
    ws.revalidate_every(REVALIDATE_INTERVAL);
    let conn = Conn::of(&ws);
    let mut credential = Credential::of(ws.as_ref());
    let result = session(&socket, &mut ws, &conn, &mut credential).await;
    // 退出全部 topic 并解除登记；之后的广播不会再到这条连接。
    conn.retire();
    result
}

async fn session(
    socket: &Socket,
    ws: &mut Ws,
    conn: &Conn,
    credential: &mut Option<Credential>,
) -> Result<(), AppErr> {
    let mut idle = idle_ticks(credential.as_ref());
    loop {
        tokio::select! {
            frame = ws.recv() => {
                let Some(frame) = frame? else {
                    return Ok(());
                };
                let Some(reply) = handle(socket, conn, &frame).await else {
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
                let Some(current) = credential.as_mut() else {
                    continue;
                };
                current.refresh().await?;
            }
        }
    }
}

async fn handle(socket: &Socket, conn: &Conn, frame: &WsFrame) -> Option<Reply> {
    match Request::parse(frame) {
        Ok(Request::Subscribe(request)) => Some(join::subscribe(conn, request).await),
        Ok(Request::Unsubscribe(request)) => Some(join::unsubscribe(conn, request)),
        Ok(Request::Event(event)) => socket.routes.dispatch(conn, event).await,
        Err(bad) => Some(Reply::bad_frame(bad)),
    }
}
