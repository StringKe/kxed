use super::*;
use crate::http::extract::FromRequestParts;
use crate::http::{Body, Request};
use futures_util::{SinkExt, stream};
use http::header::{
    CONNECTION, HeaderValue, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY, SEC_WEBSOCKET_PROTOCOL,
    SEC_WEBSOCKET_VERSION, UPGRADE,
};
use std::collections::hash_map::DefaultHasher;
use std::hash::Hasher;

#[test]
fn utf8_bytes_validates_once_and_preserves_equality_and_bytes() {
    assert!(Utf8Bytes::try_from(Bytes::from_static(&[0xff, 0xfe])).is_err());

    let static_val = Utf8Bytes::from_static("hello-世界");
    let owned_val = Utf8Bytes::try_from(Bytes::from_static("hello-世界".as_bytes())).unwrap();
    let string_val = Utf8Bytes::from("hello-世界".to_owned());
    assert_eq!(static_val, owned_val);
    assert_eq!(owned_val, string_val);
    assert_eq!(owned_val.as_str(), "hello-世界");

    let hash_of = |v: &Utf8Bytes| {
        let mut h = DefaultHasher::new();
        v.hash(&mut h);
        h.finish()
    };
    assert_eq!(hash_of(&static_val), hash_of(&owned_val));
    assert_eq!(owned_val.into_bytes().as_ref(), "hello-世界".as_bytes());
}

#[tokio::test]
async fn ws_upgrade_selects_protocol_by_server_preference_and_skips_bearer() {
    let (mut parts, _) = Request::get("/ws")
        .header(UPGRADE, "websocket")
        .header(CONNECTION, "Upgrade")
        .header(SEC_WEBSOCKET_VERSION, "13")
        .header(SEC_WEBSOCKET_KEY, "dGhlIHNhbXBsZSBub25jZQ==")
        .header(
            SEC_WEBSOCKET_PROTOCOL,
            "bearer.secret, client-first, server-first",
        )
        .body(Body::empty())
        .unwrap()
        .into_parts();

    let upgrade = WsUpgrade::from_request_parts(&mut parts, &())
        .await
        .expect("valid upgrade")
        .protocols(["bearer.secret", "server-first", "client-first"]);
    assert_eq!(upgrade.selected_protocol(), Some("server-first"));
}

#[tokio::test]
async fn ws_upgrade_on_upgrade_computes_rfc6455_accept_and_hands_over_socket() {
    let (tx, rx) = tokio::sync::oneshot::channel::<String>();
    let (mut parts, _) = Request::get("/ws")
        .header(UPGRADE, "websocket")
        .header(CONNECTION, "Upgrade")
        .header(SEC_WEBSOCKET_VERSION, "13")
        .header(SEC_WEBSOCKET_KEY, "dGhlIHNhbXBsZSBub25jZQ==")
        .header(SEC_WEBSOCKET_PROTOCOL, "chat")
        .body(Body::empty())
        .unwrap()
        .into_parts();

    fn mock_extract(_ext: &mut http::Extensions) -> Option<WsUpgradeSpawner> {
        Some(WsUpgradeSpawner::new(|cfg, cb| {
            let sink: WsSink =
                Box::pin(futures_util::sink::drain().sink_map_err(|never| match never {}));
            let stream: WsStream = Box::pin(stream::iter([Ok(WsMessage::Text(
                Utf8Bytes::from_static("ping"),
            ))]));
            let socket = WebSocket::new(sink, stream, cfg.selected_protocol);
            tokio::spawn(cb(socket));
        }))
    }

    parts
        .extensions
        .insert(WsUpgradeDriver::from_extractor(mock_extract));

    let upgrade = WsUpgrade::from_request_parts(&mut parts, &())
        .await
        .expect("valid upgrade")
        .protocols(["chat"]);
    let response = upgrade.on_upgrade(move |mut socket| async move {
        let proto = socket.protocol().unwrap_or_default().to_owned();
        let first = match socket.recv().await {
            Some(Ok(WsMessage::Text(text))) => text.as_str().to_owned(),
            _ => String::new(),
        };
        let _ = tx.send(format!("{proto}:{first}"));
    });

    assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
    assert_eq!(
        response.headers().get(SEC_WEBSOCKET_ACCEPT),
        Some(&HeaderValue::from_static("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="))
    );
    assert_eq!(
        response.headers().get(SEC_WEBSOCKET_PROTOCOL),
        Some(&HeaderValue::from_static("chat"))
    );
    assert_eq!(rx.await.unwrap(), "chat:ping");
}

#[tokio::test]
async fn ws_upgrade_on_upgrade_without_driver_returns_500_and_skips_callback() {
    let (mut parts, _) = Request::get("/ws")
        .header(UPGRADE, "websocket")
        .header(CONNECTION, "Upgrade")
        .header(SEC_WEBSOCKET_VERSION, "13")
        .header(SEC_WEBSOCKET_KEY, "dGhlIHNhbXBsZSBub25jZQ==")
        .body(Body::empty())
        .unwrap()
        .into_parts();

    let upgrade = WsUpgrade::from_request_parts(&mut parts, &())
        .await
        .expect("valid upgrade");
    assert_eq!(upgrade.max_message_size(), 64 * 1024 * 1024);
    assert_eq!(upgrade.max_frame_size(), 16 * 1024 * 1024);

    let called = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let called_in_cb = called.clone();
    let response = upgrade.on_upgrade(move |_socket| async move {
        called_in_cb.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!called.load(std::sync::atomic::Ordering::SeqCst));
}
