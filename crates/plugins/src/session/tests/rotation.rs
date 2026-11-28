//! `cycle_id_keep_old` 换新 id 但保留轮换前记录，轮换前 id 由调用方在保存成功后清理。

use super::support::body;
use crate::session::{
    cycle_id_keep_old, MemorySessionStore, Session, SessionKey, SessionPlugin, SessionReader,
};
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::routing::get;
use axum::Router;
use kxed_core::testing::PluginHarness;
use tower::ServiceExt;

async fn open(session: Session) -> String {
    session.insert("counter", 7_u64).await.unwrap();
    session.save().await.unwrap();
    session.id().map(|id| id.to_string()).unwrap_or_default()
}

async fn rotate(session: Session) -> String {
    session.insert("counter", 7_u64).await.unwrap();
    let previous = cycle_id_keep_old(&session).await.unwrap();
    session.save().await.unwrap();
    previous.map(|id| id.to_string()).unwrap_or_default()
}

fn request_to(uri: &str, cookie: Option<&str>) -> Request {
    let mut builder = Request::builder().uri(uri);
    if let Some(cookie) = cookie {
        builder = builder.header(COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

fn cookie_of(headers: &axum::http::HeaderMap) -> String {
    headers
        .get(SET_COOKIE)
        .expect("a saved session sets a cookie")
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn rotating_keeps_the_old_record_until_the_caller_deletes_it() {
    let store = MemorySessionStore::new(16, 16);
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::backend(store))
        .boot_http(
            Router::new()
                .route("/first", get(open))
                .route("/rotate", get(rotate)),
            None,
        )
        .await
        .unwrap();
    let reader = running.state::<SessionReader>().unwrap();

    let first = running
        .http()
        .unwrap()
        .oneshot(request_to("/first", None))
        .await
        .unwrap();
    let cookie = cookie_of(first.headers());
    let previous = body(first.into_body()).await;
    assert!(!previous.is_empty(), "the first save reuses no previous id");

    let rotated = running
        .http()
        .unwrap()
        .oneshot(request_to("/rotate", Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(
        body(rotated.into_body()).await,
        previous,
        "the caller gets the id that was replaced"
    );
    let previous: tower_sessions::session::Id = previous.parse().unwrap();
    assert_eq!(
        reader
            .read(SessionKey::of(&previous), "counter")
            .await
            .unwrap(),
        Some(serde_json::json!(7)),
        "the old record still holds its data until the caller deletes it"
    );

    reader.delete(previous).await.unwrap();
    assert_eq!(
        reader
            .read(SessionKey::of(&previous), "counter")
            .await
            .unwrap(),
        None
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn rotating_without_a_stored_record_reports_nothing_to_keep() {
    let store = MemorySessionStore::new(16, 16);
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::backend(store))
        .boot_http(Router::new().route("/rotate", get(rotate)), None)
        .await
        .unwrap();
    let response = running
        .http()
        .unwrap()
        .oneshot(request_to("/rotate", None))
        .await
        .unwrap();
    assert_eq!(
        body(response.into_body()).await,
        "",
        "a visit without a stored record has nothing to keep"
    );
    running.shutdown().await.unwrap();
}
