//! relay 事件的参数：`Msg<E>` 按事件类型解码事件体，`Topic` 给出已订阅的 topic；失败直接成为这次事件的回复。

use super::Conn;
use super::dispatch::Inbound;
use crate::{AppCtx, AppErr};
use kxed_core::http::StatusCode;
use kxed_runtime::event::Event;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::future::Future;
use std::ops::Deref;
use std::sync::Arc;

/// 一次上行的上下文：事件内容与连接句柄。
pub struct EventCx {
    conn: Conn,
    inbound: Inbound,
}

impl EventCx {
    pub(super) fn event(conn: Conn, inbound: Inbound) -> Self {
        Self { conn, inbound }
    }

    pub fn conn(&self) -> &Conn {
        &self.conn
    }

    /// 事件名。
    pub fn kind(&self) -> &str {
        &self.inbound.kind
    }

    /// 帧里的 `topic`，不检查是否已订阅，要检查用 [`Topic`]。
    pub fn topic(&self) -> Option<&str> {
        self.inbound.topic.as_deref()
    }

    pub(super) fn body(&self) -> &Value {
        &self.inbound.body
    }
}

/// 让 `cx.require_identity()` 等扩展方法直接可用，身份按这条连接的认证记录复查。
impl AsRef<AppCtx> for EventCx {
    fn as_ref(&self) -> &AppCtx {
        self.conn.as_ref()
    }
}

/// relay 的参数。自定义 extractor 实现这个 trait。
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a relay parameter",
    label = "this parameter cannot be extracted from a connection event",
    note = "use `Msg<E>`, `Topic`, `Conn` or `AppCtx`, or implement `FromConn` for your own extractor"
)]
pub trait FromConn: Sized + Send + 'static {
    fn from_conn(cx: &EventCx) -> impl Future<Output = Result<Self, AppErr>> + Send;
}

fn bad_body() -> AppErr {
    AppErr::bad_request("the event body does not match its type").with_code("bad_body")
}

/// 按 `E` 解码事件体；失败回 400 `bad_body`，不回 serde 原文以免泄漏类型细节。
pub struct Msg<E>(pub E);

impl<E: Event + DeserializeOwned> FromConn for Msg<E> {
    async fn from_conn(cx: &EventCx) -> Result<Self, AppErr> {
        E::deserialize(cx.body()).map(Msg).map_err(|_| bad_body())
    }
}

/// 帧里的 `topic`，且本连接已订阅它。
#[derive(Clone, Debug)]
pub struct Topic {
    name: Arc<str>,
}

impl Topic {
    pub fn as_str(&self) -> &str {
        &self.name
    }
}

impl Deref for Topic {
    type Target = str;

    fn deref(&self) -> &str {
        &self.name
    }
}

impl std::fmt::Display for Topic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

impl FromConn for Topic {
    async fn from_conn(cx: &EventCx) -> Result<Self, AppErr> {
        let Some(name) = cx.topic() else {
            return Err(AppErr::bad_request("this event needs a topic").with_code("missing_topic"));
        };
        if !cx.conn.is_joined(name) {
            return Err(AppErr::new(
                StatusCode::FORBIDDEN,
                "this connection has not subscribed to the topic",
            )
            .with_code("not_subscribed"));
        }
        Ok(Self {
            name: Arc::from(name),
        })
    }
}

impl FromConn for AppCtx {
    async fn from_conn(cx: &EventCx) -> Result<Self, AppErr> {
        Ok(cx.as_ref().clone())
    }
}

impl FromConn for Conn {
    async fn from_conn(cx: &EventCx) -> Result<Self, AppErr> {
        Ok(cx.conn.clone())
    }
}
