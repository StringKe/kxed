use super::error::QuoteError;
use kxed::error::{CallRetry, FailureClass};
use kxed::prelude::*;
use kxed::serde_json::Value;
use kxed::tokio::io::{AsyncReadExt, AsyncWriteExt};
use kxed::tokio::net::TcpStream;
use std::sync::atomic::{AtomicU32, Ordering};

#[test]
fn business_errors_are_settled_and_framework_errors_keep_their_class() {
    for (error, code) in [
        (QuoteError::UnknownSku("durian".into()), "unknown_sku"),
        (QuoteError::InvalidQuantity { max: 1 }, "invalid_quantity"),
    ] {
        assert_eq!(error.code(), code, "{error}");
        assert_eq!(error.class(), FailureClass::Settled, "{error}");
        assert!(
            error.may_have_executed() && !error.class().can_retry(true),
            "{error}"
        );
    }
    let panicked = QuoteError::from(DispatchError::Panic);
    assert_eq!(panicked.class(), FailureClass::Indeterminate);
    assert!(panicked.may_have_executed());
    let unavailable = QuoteError::from(DispatchError::Unavailable);
    assert!(unavailable.class().can_retry(false) && !unavailable.may_have_executed());
    let cases = [
        (
            DispatchError::Unavailable,
            StatusCode::SERVICE_UNAVAILABLE,
            FailureClass::NotExecuted,
        ),
        (
            DispatchError::Timeout,
            StatusCode::GATEWAY_TIMEOUT,
            FailureClass::Indeterminate,
        ),
        (
            DispatchError::Interrupted,
            StatusCode::BAD_GATEWAY,
            FailureClass::Indeterminate,
        ),
        (
            DispatchError::NoExecutor,
            StatusCode::SERVICE_UNAVAILABLE,
            FailureClass::NotExecuted,
        ),
        (
            DispatchError::TooLarge,
            StatusCode::PAYLOAD_TOO_LARGE,
            FailureClass::Settled,
        ),
    ];
    for (dispatch, status, class) in cases {
        let error = AppErr::from(QuoteError::from(dispatch));
        assert_eq!(
            (error.code(), error.status(), error.class()),
            (Some(dispatch.code()), status, class)
        );
    }
}

#[test]
fn business_errors_convert_with_their_declared_status_and_keep_the_class() {
    let cases = [
        (
            QuoteError::UnknownSku("durian".into()),
            StatusCode::NOT_FOUND,
            "sku durian is not in the catalog",
        ),
        (
            QuoteError::InvalidQuantity { max: 1000 },
            StatusCode::UNPROCESSABLE_ENTITY,
            "quantity must be between 1 and 1000",
        ),
    ];
    for (error, status, message) in cases {
        let code = error.code();
        let converted = AppErr::from(error);
        assert_eq!(
            (
                converted.status(),
                converted.code(),
                converted.to_string(),
                converted.class(),
                converted.may_have_executed(),
            ),
            (
                status,
                Some(code),
                message.to_owned(),
                FailureClass::Settled,
                true
            )
        );
    }
}

async fn attempts_until(idempotent: bool, failure: QuoteError, failures: u32) -> (bool, u32) {
    let calls = AtomicU32::new(0);
    let retry = if idempotent {
        CallRetry::new(3).idempotent()
    } else {
        CallRetry::new(3)
    };
    let result = retry
        .run(|| {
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
        Ok(done) => done.attempts,
        Err(failed) => failed.attempts,
    };
    assert_eq!(attempts, calls.load(Ordering::SeqCst));
    (result.is_ok(), attempts)
}

#[kxed::tokio::test]
async fn the_gateway_resends_only_what_the_class_allows() {
    let unavailable = QuoteError::from(DispatchError::Unavailable);
    let timeout = QuoteError::from(DispatchError::Timeout);
    assert_eq!(
        attempts_until(false, unavailable.clone(), 1).await,
        (true, 2)
    );
    assert_eq!(attempts_until(false, unavailable, 5).await, (false, 3));
    assert_eq!(attempts_until(true, timeout.clone(), 1).await, (true, 2));
    assert_eq!(attempts_until(false, timeout, 1).await, (false, 1));
    let unknown = QuoteError::UnknownSku("x".into());
    assert_eq!(attempts_until(true, unknown, 1).await, (false, 1));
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

#[kxed::tokio::test(flavor = "multi_thread")]
async fn one_process_executes_locally_and_returns_business_errors_unchanged() {
    let mut loader = ConfigLoader::testing();
    for path in [
        "server.http.bind",
        "fabric.cluster.bind",
        "fabric.gossip.bind",
    ] {
        loader = loader.with_override(path, "127.0.0.1:0").unwrap();
    }
    let running = super::app().config(loader).start().await.unwrap();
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
        (404, &"unknown_sku".into(), &"settled".into(), &1.into())
    );
    let (status, invalid) = get(address, "/quotes/apple/0").await;
    assert_eq!(
        (status, &invalid["error"]),
        (422, &"invalid_quantity".into())
    );
    running.shutdown().await.unwrap();
}
