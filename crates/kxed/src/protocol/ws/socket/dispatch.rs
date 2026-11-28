//! 上行事件的分发：relay 事件表、帧里取出的 `Inbound`、错误到 `reply` 与 `error` 的映射、handler 的 panic 边界。
//! 带 `ref` 的请求必有且只有一次回复；没有 `ref` 的事件成功不回包，失败回 `error` 帧。

use super::extract::EventCx;
use super::frames::{EventFrame, Reply};
use super::Conn;
use crate::AppErr;
use axum::http::StatusCode;
use futures_util::future::BoxFuture;
use kxed_core::{catch_handler_panic, CaughtPanic};
use serde_json::Value;
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

/// 一条已装配好的 handler：取 extractor、调用、把返回值收成 `body`。
pub type Route =
    Arc<dyn Fn(Arc<EventCx>) -> BoxFuture<'static, Result<Option<Value>, AppErr>> + Send + Sync>;

/// 一次上行的内容，与 wire 无关：将来换 codec 只需产出它；`ref` 只用于回复，由分发处持有。
/// join 时 `kind` 为空，`body` 是 join 载荷。
pub(super) struct Inbound {
    pub kind: String,
    pub body: Value,
    pub topic: Option<String>,
}

#[derive(Default)]
pub(super) struct Routes(HashMap<&'static str, Route>);

impl Routes {
    /// 同名重复登记是启动期的编程错误，保留先登记的那一个。
    pub(super) fn insert(&mut self, kind: &'static str, route: Route) -> Result<(), String> {
        if self.0.contains_key(kind) {
            return Err(format!("Socket: event {kind} is already registered"));
        }
        self.0.insert(kind, route);
        Ok(())
    }

    pub(super) async fn dispatch(&self, conn: &Conn, frame: EventFrame) -> Option<Reply> {
        let EventFrame {
            kind,
            body,
            topic,
            reference,
        } = frame;
        let Some(route) = self.0.get(kind.as_str()) else {
            return answer(reference, topic, Some(kind), Err(unknown_event()));
        };
        let cx = EventCx::event(
            conn.clone(),
            Inbound {
                kind: kind.clone(),
                body,
                topic: topic.clone(),
            },
        );
        let result = run(route, cx).await;
        answer(reference, topic, Some(kind), result)
    }
}

fn unknown_event() -> AppErr {
    AppErr::new(StatusCode::NOT_FOUND, "no handler for this event").with_code("unknown_event")
}

/// 跑一条 route，panic 收成 500；payload 可能含业务数据，日志与上报只带源码位置。
pub(super) async fn run(route: &Route, cx: EventCx) -> Result<Option<Value>, AppErr> {
    guarded("socket", route(Arc::new(cx))).await
}

/// 同 `run`，供订阅路径里不经 `Route` 的用户回调共用同一个 panic 边界。
pub(super) async fn guarded<T>(
    surface: &'static str,
    work: impl Future<Output = Result<T, AppErr>>,
) -> Result<T, AppErr> {
    match catch_handler_panic(surface, work).await {
        Ok(result) => result,
        Err(CaughtPanic { location }) => {
            tracing::error!(location, "socket handler panicked");
            Err(AppErr::internal("socket handler panicked"))
        }
    }
}

/// 把 handler 的结果映射成要发的帧：有 `ref` 回 `reply`；没有 `ref` 的成功不回包，失败回 `error`。
pub(super) fn answer(
    reference: Option<String>,
    topic: Option<String>,
    kind: Option<String>,
    result: Result<Option<Value>, AppErr>,
) -> Option<Reply> {
    match (result, reference) {
        (Ok(body), Some(reference)) => Some(Reply::ok(Some(reference), topic, body).fit()),
        (Ok(_), None) => None,
        (Err(error), reference) => {
            let (status, code) = describe(&error, kind.as_deref(), None);
            Some(match reference {
                Some(reference) => Reply::failed(Some(reference), topic, status, &code),
                None => Reply::error(kind, status, &code),
            })
        }
    }
}

/// 订阅的失败回复：错误没有自己的 `error` 码时用 `fallback`。
pub(super) fn failure(
    reference: Option<String>,
    topic: Option<String>,
    error: &AppErr,
    fallback: &str,
) -> Reply {
    let (status, code) = describe(error, None, Some(fallback));
    Reply::failed(reference, topic, status, &code)
}

/// 线上与日志都只给状态码与 `error` 码，不带消息：5xx 的消息可能含存储或序列化的内部细节与业务数据。
fn describe(error: &AppErr, kind: Option<&str>, fallback: Option<&str>) -> (u16, String) {
    let status = error.status();
    // 兜底码只描述 4xx 的拒绝：5xx 一律是 `internal`，不能被说成「被拒绝」。
    let code = match (error.code(), fallback) {
        (Some(code), _) => code.to_owned(),
        (None, Some(fallback)) if !status.is_server_error() => fallback.to_owned(),
        (None, _) => default_code(status),
    };
    if status.is_server_error() {
        tracing::warn!(status = status.as_u16(), kind, code, "socket event failed");
    }
    (status.as_u16(), code)
}

fn default_code(status: StatusCode) -> String {
    if status.is_server_error() {
        return "internal".to_owned();
    }
    status.canonical_reason().map_or_else(
        || "error".to_owned(),
        |reason| reason.to_lowercase().replace(' ', "_"),
    )
}
