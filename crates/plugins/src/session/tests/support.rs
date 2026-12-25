use crate::session::Session;
use http_body_util::BodyExt;
use kxed_core::http::Body;
use kxed_core::http::Request;
use kxed_core::http::header::COOKIE;
use time::OffsetDateTime;
use tower_sessions_core::session::{Id, Record};

pub(super) async fn counter(session: Session) -> String {
    let value = session.get::<u64>("counter").await.unwrap().unwrap_or(0);
    session.insert("counter", value + 1).await.unwrap();
    value.to_string()
}

// 签名与加密的 cookie 只能通过「明文 session id 是否出现在 cookie 值里」判定，因此把 id 一起回给测试。
pub(super) async fn counter_with_id(session: Session) -> String {
    let value = session.get::<u64>("counter").await.unwrap().unwrap_or(0);
    session.insert("counter", value + 1).await.unwrap();
    let id = session.id().map(|id| id.to_string()).unwrap_or_default();
    format!("{value}|{id}")
}

pub(super) async fn oversized_record(session: Session) -> &'static str {
    session.insert("blob", "x".repeat(512)).await.unwrap();
    "stored"
}

pub(super) fn request(cookie: Option<&str>) -> Request {
    let mut builder = Request::builder().uri("/");
    if let Some(cookie) = cookie {
        builder = builder.header(COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

pub(super) async fn body(body: Body) -> String {
    let bytes = body.collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

pub(super) fn record(expiry_date: OffsetDateTime) -> Record {
    Record {
        id: Id::default(),
        data: Default::default(),
        expiry_date,
    }
}
