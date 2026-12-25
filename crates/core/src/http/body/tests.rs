use super::*;
use crate::http::{Router, post};
use futures_util::{StreamExt, stream};

#[tokio::test]
async fn collect_limited_maps_inner_length_limit_error_to_413_json() {
    let limited = Body::new(Limited::new(Body::from("0123456789"), 4));
    let err = limited.collect_limited(1024).await.unwrap_err();
    assert!(matches!(err, BodyLimitError::TooLarge { .. }));

    let res = err.into_app_err().into_response();
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let bytes = to_bytes(res.into_body(), 4096).await.expect("error body");
    let json: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
    assert_eq!(json["error"], "invalid_body");
}

#[tokio::test]
async fn body_limit_layer_rejects_oversized_content_length_and_streaming_body() {
    let router = Router::new()
        .route(
            "/raw",
            post(|body: Body| async move {
                match body.collect_limited(1024).await {
                    Ok(bytes) => (StatusCode::OK, bytes).into_response(),
                    Err(err) => err.into_app_err().into_response(),
                }
            }),
        )
        .layer(BodyLimit::layer(8));

    // 1) Content-Length 预检直接返回 413 JSON
    let precheck = router
        .call_oneshot(
            Request::post("/raw")
                .header(http::header::CONTENT_LENGTH, "16")
                .body(Body::from("0123456789abcdef"))
                .unwrap(),
        )
        .await;
    assert_eq!(precheck.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let pre_json: serde_json::Value =
        serde_json::from_slice(&to_bytes(precheck.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(pre_json["error"], "invalid_body");

    // 2) 无 Content-Length 流式写入超限仍被 Limited 强制截断为 413 JSON
    let streaming = Body::from_stream(stream::iter([
        Ok::<Bytes, std::io::Error>(Bytes::from_static(b"12345")),
        Ok(Bytes::from_static(b"67890")),
    ]));
    let stream_res = router
        .call_oneshot(Request::post("/raw").body(streaming).unwrap())
        .await;
    assert_eq!(stream_res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let stream_json: serde_json::Value =
        serde_json::from_slice(&to_bytes(stream_res.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(stream_json["error"], "invalid_body");
}

#[tokio::test]
async fn body_into_data_stream_yields_all_chunks() {
    let body = Body::from_stream(stream::iter([
        Ok::<Bytes, std::io::Error>(Bytes::from_static(b"hello ")),
        Ok(Bytes::from_static(b"world")),
    ]));
    let mut stream = body.into_data_stream();
    let mut collected = Vec::new();
    while let Some(chunk) = stream.next().await {
        collected.extend_from_slice(&chunk.expect("chunk"));
    }
    assert_eq!(collected, b"hello world");
}
