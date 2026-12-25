use super::*;
use kxed_core::http::response::Json;
use kxed_core::http::router::{Router, get as http_get, post as http_post};
use kxed_core::http::{Body, HeaderMap, header};
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn each_sse_line_ending_and_chunk_boundary_preserves_the_items() {
    for eol in ["\r", "\n", "\r\n"] {
        for gap in [
            "\n\n", "\n\r", "\n\r\n", "\r\r", "\r\r\n", "\r\n\n", "\r\n\r", "\r\n\r\n",
        ] {
            for bom in ["", "\u{feff}"] {
                let wire = bytes::Bytes::from(format!(
                    "{bom}event: item{eol}data: {{\"payload\":\"中\",{eol}data: \"seq\":2}}{gap}\
                     event: item{eol}data: {{\"payload\":3}}{gap}event: done{gap}"
                ));
                for split in 0..=wire.len() {
                    let chunks = [
                        wire.slice(..split),
                        bytes::Bytes::new(),
                        wire.slice(split..),
                    ];
                    let mut items = frames(stream::iter(chunks.map(Ok)).boxed());
                    let first = items.next().await.unwrap().unwrap();
                    assert_eq!(first.value, "中", "{eol:?} {gap:?} split={split}");
                    assert_eq!(first.seq, 2);
                    assert_eq!(items.next().await.unwrap().unwrap().value, 3);
                    assert!(items.next().await.is_none());
                }
            }
        }
    }
}

#[tokio::test]
async fn a_cr_terminates_the_frame_without_waiting_for_the_next_chunk() {
    use futures_util::FutureExt;
    let chunks = [
        bytes::Bytes::from_static(b"event: item\r"),
        bytes::Bytes::from_static(b"\ndata: {\"payload\":4}\r\r"),
    ];
    let mut items = frames(
        stream::iter(chunks.map(Ok))
            .chain(stream::pending())
            .boxed(),
    );
    let item = items.next().now_or_never().expect("complete frame");
    assert_eq!(item.unwrap().unwrap().value, 4);
}

#[tokio::test]
async fn every_chunk_width_preserves_utf8_order_cursors_and_terminal_frames() {
    const ITEMS: &str = concat!(
        ": ping\n\nevent: item\ndata: {\"kind\":\"item\",\"payload\":\"中🍵\"}\n\n",
        "event: item\r\ndata: {\"kind\":\"item\",\"payload\":null,\r\n",
        "data: \"seq\":42,\"epoch\":\"e\"}\r\n\r\n"
    );
    for end in ["event: done\ndata: {\"kind\":\"done\"}\n\n", ""] {
        let wire = format!("{ITEMS}{end}");
        for width in 1..=wire.len() {
            let chunks = bytes::Bytes::copy_from_slice(wire.as_bytes());
            let parts = (0..chunks.len())
                .step_by(width)
                .map(move |i| Ok(chunks.slice(i..(i + width).min(chunks.len()))));
            let mut stream = frames(stream::iter(parts).boxed());
            let first = stream.next().await.unwrap().unwrap();
            assert_eq!(first.value, "中🍵", "width={width}");
            assert_eq!((first.seq, first.epoch), (0, None));
            let next = stream.next().await.unwrap().unwrap();
            assert_eq!(next.value, Value::Null);
            assert_eq!((next.seq, next.epoch.as_deref()), (42, Some("e")));
            if end.is_empty() {
                let error = stream.next().await.unwrap().unwrap_err();
                assert_eq!(error.detail("reason"), Some("offline"));
            }
            assert!(stream.next().await.is_none());
        }
    }
}

#[tokio::test]
async fn invalid_items_and_remote_errors_terminate_without_a_synthetic_item() {
    for (frame, status) in [
        ("event: item\ndata: [1,42,\"e\"]", 502),
        ("event: error\ndata: [1,42,\"e\"]", 502),
        ("event: item\ndata: {}", 502),
        (
            "event: item\ndata: {\"payload\":1,\"seq\":7,\"epoch\":\"bad\\nid\"}",
            502,
        ),
        (
            "event: item\ndata: {\"payload\":1,\"seq\":7,\"epoch\":\"\"}",
            502,
        ),
        (
            "event: item\ndata: {\"payload\":1,\"epoch\":\"missing_seq\"}",
            502,
        ),
        (
            &format!(
                "event: item\ndata: {{\"payload\":1,\"seq\":7,\"epoch\":\"{}\"}}",
                "a".repeat(65)
            ),
            502,
        ),
        ("event: item\ndata: {", 502),
        (
            "event: error\ndata: {\"payload\":{\"error\":\"validation_failed\",\"status\":422,\"message\":\"无效\"}}",
            422,
        ),
    ] {
        let input = format!("{frame}\n\nevent: item\ndata: {{\"payload\":1}}\n\n");
        let mut stream = frames(stream::iter([Ok(input.into())]).boxed());
        let error = stream.next().await.unwrap().unwrap_err();
        assert_eq!(error.status(), status);
        if status == 502 {
            assert_eq!(error.code(), Some("rpc_remote_mismatch"));
        }
        if status == 422 {
            assert_eq!(error.to_string(), "无效");
        }
        assert!(stream.next().await.is_none());
    }
}

async fn remote(app: Router) -> (RpcRouter, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let service = app.into_service();
    let server = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let service = service.clone();
            tokio::spawn(async move {
                let io = hyper_util::rt::TokioIo::new(stream);
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(
                        io,
                        hyper::service::service_fn(move |req| {
                            let service = service.clone();
                            async move {
                                Ok::<_, std::convert::Infallible>(
                                    service.call(req.map(Body::new)).await,
                                )
                            }
                        }),
                    )
                    .await;
            });
        }
    });
    let config = crate::procedure::RpcConfig {
        remote: Some(format!("http://{addr}")),
        ..Default::default()
    };
    (RpcRouter::new(&config, 1).unwrap(), server)
}

#[tokio::test]
async fn only_the_initial_sse_bom_is_ignored_on_a_remote_subscription() {
    let app = Router::new().route(
        "/_rpc/orders.watch",
        http_post(|| async {
            let wire = concat!(
                "\u{feff}event: item\rdata: {\"payload\":\"订单\",\"seq\":3,\"epoch\":\"a\"}\r\r",
                "\u{feff}event: item\ndata: {\"payload\":0}\n\n",
                "event: done\r\n\r\n"
            );
            ([(header::CONTENT_TYPE, EVENT_STREAM)], wire)
        }),
    );
    let (router, server) = remote(app).await;
    let output = router
        .call_keyed("orders.watch", serde_json::json!({}), None)
        .await
        .unwrap();
    let WireOutput::Stream(mut items) = output else {
        panic!("expected an SSE stream");
    };
    let item = items.next().await.unwrap().unwrap();
    assert_eq!(item.value, "订单");
    assert_eq!((item.seq, item.epoch.as_deref()), (3, Some("a")));
    assert!(items.next().await.is_none());
    server.abort();
}

#[tokio::test]
async fn rpc_remote_propagates_x_request_id_on_post_and_get() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let respond = |response: Value| {
        let seen = seen.clone();
        move |headers: HeaderMap| {
            seen.lock()
                .unwrap()
                .push(headers.get("x-request-id").cloned());
            std::future::ready(Json(response.clone()))
        }
    };
    let app = Router::new()
        .route(
            "/_rpc/orders.ping",
            http_post(respond(serde_json::json!({"ok": true}))),
        )
        .route(
            "/_rpc/health",
            http_get(respond(serde_json::json!({"status": "ok"}))),
        );
    let (router, server) = remote(app).await;
    let req_ctx =
        kxed_core::RequestContext::new("req-rpc-remote-99", kxed_core::plugin::AppState::default());
    kxed_core::audit::within_request(req_ctx, async {
        let out = router
            .call_keyed("orders.ping", serde_json::json!({}), None)
            .await
            .unwrap();
        assert!(matches!(out, WireOutput::Value(v) if v["ok"] == true));
        let val = router.get("/_rpc/health").await.unwrap();
        assert_eq!(val["status"], "ok");
    })
    .await;

    server.abort();
    assert_eq!(
        seen.lock().unwrap().as_slice(),
        &[
            Some("req-rpc-remote-99".parse().unwrap()),
            Some("req-rpc-remote-99".parse().unwrap()),
        ]
    );
}
