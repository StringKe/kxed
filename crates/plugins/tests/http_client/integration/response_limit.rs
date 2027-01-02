use crate::{Upstream, client};
use kxed_core::http::StatusCode;
use kxed_core::testing::EVENT_LIMIT;
use kxed_plugins::http_client::{FakeResponse, HttpClient, HttpClientError, HttpFake, Method};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn raw_reply(head: &str, body: &[u8]) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let mut reply = format!("HTTP/1.1 {head}\r\nConnection: close\r\n\r\n").into_bytes();
    reply.extend_from_slice(body);
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0; 4096];
        assert_ne!(socket.read(&mut request).await.unwrap(), 0);
        socket.write_all(&reply).await.unwrap();
    });
    format!("http://{address}/payload")
}

const CHUNKED: &str = "200 OK\r\nTransfer-Encoding: chunked";
const DECLARED: &str = "200 OK\r\nContent-Length: 4";

#[tokio::test]
async fn unfinished_bodies_are_transfer_failures() {
    let http = client(EVENT_LIMIT);
    for (head, body) in [(CHUNKED, b"3\r\nabc\r\n".as_slice()), (DECLARED, b"abc")] {
        let url = raw_reply(head, body).await;
        let error = http.get(&url).send().await.unwrap_err();
        assert!(matches!(error, HttpClientError::Transfer { .. }), "{error}");
    }
}

#[tokio::test]
async fn ordinary_requests_still_read_non_success_bodies() {
    let upstream = Upstream::answering(StatusCode::BAD_REQUEST, "details").await;
    let response = client(EVENT_LIMIT)
        .get(&upstream.base)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(response.text(), "details");
}

#[tokio::test]
async fn only_a_complete_oversized_success_is_too_large() {
    let http = client(EVENT_LIMIT);
    for (head, body, complete) in [
        (DECLARED, b"abcd".as_slice(), true),
        (DECLARED, b"abc", false),
        (CHUNKED, b"2\r\nab\r\n2\r\ncd\r\n0\r\n\r\n", true),
        (CHUNKED, b"2\r\nab\r\n2\r\ncd\r\n", false),
    ] {
        for limit in 0..=5 {
            let url = raw_reply(head, body).await;
            let result = http.get(&url).max_response_bytes(limit).send().await;
            if !complete {
                assert!(
                    matches!(result, Err(HttpClientError::Transfer { .. })),
                    "{result:?}"
                );
            } else if limit < 4 {
                assert!(
                    matches!(result, Err(HttpClientError::TooLarge { limit: actual, .. }) if actual == limit),
                    "{result:?}"
                );
            } else {
                assert_eq!(result.unwrap().bytes().as_ref(), b"abcd");
            }
        }
    }
    let empty = raw_reply(CHUNKED, b"0\r\n\r\n").await;
    assert!(
        http.get(&empty)
            .max_response_bytes(0)
            .send()
            .await
            .unwrap()
            .bytes()
            .is_empty()
    );
}

#[tokio::test]
async fn a_limit_is_local_to_one_request_and_does_not_retry_a_settled_result() {
    let http = client(EVENT_LIMIT);
    let upstream = Upstream::answering(StatusCode::OK, "large").await;
    let error = http
        .get(&upstream.base)
        .max_response_bytes(1)
        .retry(3, Duration::ZERO)
        .send()
        .await
        .unwrap_err();
    assert!(matches!(error, HttpClientError::TooLarge { limit: 1, .. }));
    assert_eq!(upstream.hits(), 1);
    assert_eq!(
        http.get(&upstream.base).receive_text().await.unwrap(),
        "large"
    );
}

#[tokio::test]
async fn discarding_excess_bytes_uses_the_request_deadline_and_releases_the_slot() {
    use kxed_plugins::http_client::HttpClientConfig;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let http = HttpClient::new(&HttpClientConfig::default().with_max_in_flight(1)).unwrap();
    let upstream = async {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0; 4096];
        assert_ne!(socket.read(&mut request).await.unwrap(), 0);
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nab")
            .await
            .unwrap();
        socket
    };
    let request = http
        .get(&url)
        .max_response_bytes(1)
        .timeout(Duration::from_secs(1));
    let (stream, result) = Box::pin(tokio::time::timeout(EVENT_LIMIT, async {
        tokio::join!(upstream, request.send())
    }))
    .await
    .unwrap();
    assert!(
        matches!(result, Err(HttpClientError::Timeout { .. })),
        "{result:?}"
    );
    drop(stream);
    let next = Upstream::answering(StatusCode::OK, "ready").await;
    assert_eq!(http.get(&next.base).receive_text().await.unwrap(), "ready");
}

#[tokio::test]
async fn error_bodies_can_be_skipped_even_when_the_connection_breaks() {
    let http = client(EVENT_LIMIT);
    for code in [302, 404, 503] {
        let head = format!("{code} Error\r\nContent-Length: 10\r\nRetry-After: 7");
        let url = raw_reply(&head, b"short").await;
        let reply = http
            .get(&url)
            .max_response_bytes(3)
            .skip_error_body()
            .send()
            .await
            .unwrap();
        assert_eq!(reply.status().as_u16(), code);
        assert_eq!(reply.header("retry-after"), Some("7"));
        assert!(reply.bytes().is_empty());
    }
}

#[tokio::test]
async fn fake_and_network_apply_the_same_request_limit() {
    for status in [StatusCode::OK, StatusCode::BAD_REQUEST] {
        let upstream = Upstream::answering(status, "details").await;
        let fake = HttpFake::new().route(Method::GET, "*", move |_| {
            FakeResponse::text("details").with_status(status.as_u16())
        });
        for http in [client(EVENT_LIMIT), HttpClient::fake(&fake)] {
            let request = || http.get(&upstream.base).max_response_bytes(3);
            let reply = request().send().await;
            if status.is_success() {
                assert!(
                    matches!(reply, Err(HttpClientError::TooLarge { limit: 3, .. })),
                    "{reply:?}"
                );
            } else {
                assert_eq!(reply.unwrap().text(), "det");
                assert!(
                    request()
                        .skip_error_body()
                        .send()
                        .await
                        .unwrap()
                        .bytes()
                        .is_empty()
                );
            }
        }
    }
}
