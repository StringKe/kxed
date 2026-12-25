//! `cycle_id_keep_old` 换新 id 但保留轮换前记录，轮换前 id 由调用方在保存成功后清理。

use super::support::body;
use crate::session::{
    MemorySessionStore, Session, SessionKey, SessionPlugin, SessionReader, cycle_id_keep_old,
};
use kxed_core::http::header::{COOKIE, SET_COOKIE};
use kxed_core::http::{Body, Request, Router, StatusCode, get};
use kxed_core::testing::PluginHarness;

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

fn cookie_of(headers: &kxed_core::http::HeaderMap) -> String {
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
        .call_oneshot(request_to("/first", None))
        .await;
    let cookie = cookie_of(first.headers());
    let previous = body(first.into_body()).await;
    assert!(!previous.is_empty(), "the first save reuses no previous id");

    let rotated = running
        .http()
        .unwrap()
        .call_oneshot(request_to("/rotate", Some(&cookie)))
        .await;
    assert_eq!(
        body(rotated.into_body()).await,
        previous,
        "the caller gets the id that was replaced"
    );
    let previous: tower_sessions_core::session::Id = previous.parse().unwrap();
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
        .call_oneshot(request_to("/rotate", None))
        .await;
    assert_eq!(
        body(response.into_body()).await,
        "",
        "a visit without a stored record has nothing to keep"
    );
    running.shutdown().await.unwrap();
}

async fn rotate_then_fail(session: Session) -> StatusCode {
    session.insert("counter", 7_u64).await.unwrap();
    let _ = cycle_id_keep_old(&session).await.unwrap();
    session.save().await.unwrap();
    session.insert("after_rotate", "persisted").await.unwrap();
    StatusCode::INTERNAL_SERVER_ERROR
}

async fn mutate_then_fail(session: Session) -> StatusCode {
    session.insert("should_not_save", "dropped").await.unwrap();
    StatusCode::INTERNAL_SERVER_ERROR
}

async fn read_after(session: Session) -> String {
    session
        .get::<String>("after_rotate")
        .await
        .unwrap()
        .unwrap_or_default()
}

#[tokio::test]
async fn rotated_session_persists_post_rotation_changes_on_server_error() {
    let store = MemorySessionStore::new(16, 16);
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::backend(store))
        .boot_http(
            Router::new()
                .route("/first", get(open))
                .route("/rotate-fail", get(rotate_then_fail))
                .route("/mutate-fail", get(mutate_then_fail))
                .route("/read-after", get(read_after)),
            None,
        )
        .await
        .unwrap();
    let reader = running.state::<SessionReader>().unwrap();

    let first = running
        .http()
        .unwrap()
        .call_oneshot(request_to("/first", None))
        .await;
    let cookie = cookie_of(first.headers());

    let failed_after_rotate = running
        .http()
        .unwrap()
        .call_oneshot(request_to("/rotate-fail", Some(&cookie)))
        .await;
    assert_eq!(
        failed_after_rotate.status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
    let rotated_cookie = cookie_of(failed_after_rotate.headers());
    assert_ne!(rotated_cookie, cookie);

    let read = running
        .http()
        .unwrap()
        .call_oneshot(request_to("/read-after", Some(&rotated_cookie)))
        .await;
    assert_eq!(body(read.into_body()).await, "persisted");

    let rotated_id: tower_sessions_core::session::Id =
        rotated_cookie.split_once('=').unwrap().1.parse().unwrap();
    let failed_without_rotate = running
        .http()
        .unwrap()
        .call_oneshot(request_to("/mutate-fail", Some(&rotated_cookie)))
        .await;
    assert_eq!(
        failed_without_rotate.status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
    assert_eq!(
        reader
            .read(SessionKey::of(&rotated_id), "should_not_save")
            .await
            .unwrap(),
        None,
        "non-rotated 5xx response must still skip saving session mutations"
    );
    running.shutdown().await.unwrap();
}
