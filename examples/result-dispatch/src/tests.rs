use super::error::{QuoteError, Retry};
use super::with_retry;
use kxed::axum::http::StatusCode;
use kxed::serde_json::Value;
use kxed::{AppErr, ConfigLoader};
use std::sync::atomic::{AtomicU32, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

fn framework(status: StatusCode, code: &'static str) -> QuoteError {
    QuoteError::from(AppErr::new(status, code).with_code(code))
}

#[test]
fn dispatch_codes_decide_whether_a_call_may_be_sent_again() {
    let cases = [
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "dispatch_unavailable",
            Retry::Safe,
        ),
        (
            StatusCode::GATEWAY_TIMEOUT,
            "dispatch_timeout",
            Retry::IfIdempotent,
        ),
        (
            StatusCode::BAD_GATEWAY,
            "dispatch_interrupted",
            Retry::IfIdempotent,
        ),
        (
            StatusCode::BAD_GATEWAY,
            "dispatch_reply_undeliverable",
            Retry::Never,
        ),
        (
            StatusCode::BAD_GATEWAY,
            "dispatch_reply_undecodable",
            Retry::Never,
        ),
        (StatusCode::NOT_FOUND, "dispatch_no_route", Retry::Never),
        (
            StatusCode::PAYLOAD_TOO_LARGE,
            "dispatch_too_large",
            Retry::Never,
        ),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "dispatch_encode",
            Retry::Never,
        ),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "dispatch_panic",
            Retry::Never,
        ),
    ];
    for (status, code, retry) in cases {
        let error = framework(status, code);
        assert_eq!(
            (error.code(), error.status(), error.retry()),
            (code, status, retry)
        );
    }
    assert_eq!(
        QuoteError::UnknownSku("durian".into()).retry(),
        Retry::Never
    );
    assert_eq!(QuoteError::InvalidQuantity { max: 1 }.retry(), Retry::Never);
}

async fn attempts_until(idempotent: bool, failure: QuoteError, failures: u32) -> (bool, u32) {
    let calls = AtomicU32::new(0);
    let result = with_retry(idempotent, || {
        let call = calls.fetch_add(1, Ordering::SeqCst);
        let failure = failure.clone();
        async move {
            if call < failures {
                Err(failure)
            } else {
                Ok(())
            }
        }
    })
    .await;
    let attempts = match &result {
        Ok((_, attempts)) => *attempts,
        Err(failure) => failure.attempts,
    };
    assert_eq!(attempts, calls.load(Ordering::SeqCst));
    (result.is_ok(), attempts)
}

#[tokio::test]
async fn the_gateway_resends_only_what_the_code_allows() {
    let unavailable = framework(StatusCode::SERVICE_UNAVAILABLE, "dispatch_unavailable");
    let timeout = framework(StatusCode::GATEWAY_TIMEOUT, "dispatch_timeout");
    assert_eq!(
        attempts_until(false, unavailable.clone(), 1).await,
        (true, 2)
    );
    assert_eq!(attempts_until(false, unavailable, 5).await, (false, 3));
    assert_eq!(attempts_until(true, timeout.clone(), 1).await, (true, 2));
    assert_eq!(attempts_until(false, timeout, 1).await, (false, 1));
    assert_eq!(
        attempts_until(true, QuoteError::UnknownSku("x".into()), 1).await,
        (false, 1)
    );
}

async fn get(address: std::net::SocketAddr, path: &str) -> (u16, Value) {
    let mut stream = TcpStream::connect(address).await.unwrap();
    let head = format!("GET {path} HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\n\r\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    let status = response
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let body = response.split_once("\r\n\r\n").map_or("", |(_, body)| body);
    (
        status,
        kxed::serde_json::from_str(body).unwrap_or(Value::Null),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn one_process_executes_locally_and_returns_business_errors_unchanged() {
    let mut loader = ConfigLoader::testing();
    for path in [
        "server.http.bind",
        "fabric.cluster.bind",
        "fabric.gossip.bind",
    ] {
        loader = loader.with_override(path, "127.0.0.1:0").unwrap();
    }
    let running = super::app(loader).unwrap().start().await.unwrap();
    let address = running.http_addr();
    let pid = u64::from(std::process::id());

    let (status, quote) = get(address, "/quotes/apple/3").await;
    assert_eq!(status, 200, "{quote}");
    assert_eq!(quote["quote"]["total_cents"], 360);
    assert_eq!(quote["quote"]["executed_by"], pid);
    assert_eq!(quote["gateway_pid"], pid);

    let (status, unknown) = get(address, "/quotes/durian/1").await;
    assert_eq!(
        (
            status,
            &unknown["error"],
            &unknown["retry"],
            &unknown["attempts"]
        ),
        (404, &"unknown_sku".into(), &"never".into(), &1.into())
    );
    let (status, invalid) = get(address, "/quotes/apple/0").await;
    assert_eq!(
        (status, &invalid["error"]),
        (422, &"invalid_quantity".into())
    );
    running.shutdown().await.unwrap();
}
