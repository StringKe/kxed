//! request id 带进程前缀，跨副本日志能定位到进程；上游给出的合法 `x-request-id` 原样沿用。

use crate::transport_limits::{http_get, transport_config};
use kxed::app::Running;
use kxed::net::{Tcp, TcpService};
use kxed::prelude::*;
use tokio::io::AsyncReadExt;

fn request_id(response: &str) -> String {
    response
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("x-request-id")
                .then(|| value.trim().to_owned())
        })
        .unwrap_or_else(|| panic!("no x-request-id in {response}"))
}

/// `<node 8 hex>-<generation 8 hex>-<sequence 16 hex>`。
fn is_generated(id: &str) -> bool {
    let parts = id.split('-').collect::<Vec<_>>();
    parts.len() == 3
        && [8, 8, 16]
            .iter()
            .zip(&parts)
            .all(|(len, part)| part.len() == *len)
        && parts.iter().all(|part| {
            part.bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
}

fn prefix(id: &str) -> &str {
    &id[..17]
}

async fn tcp_request_id(socket: Tcp) -> Result<(), AppErr> {
    let id = socket
        .request_context()
        .map(|request| request.request_id().to_owned())
        .unwrap_or_default();
    socket.send_bytes(Bytes::from(id))?;
    Ok(())
}

async fn start() -> Running {
    App::new()
        .config(transport_config(&[]))
        .routes(|router| {
            router.get("/id", || async { "id" });
        })
        .tcp("main", TcpService::new(tcp_request_id))
        .start()
        .await
        .expect("start")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn generated_request_ids_carry_a_per_process_prefix() {
    let first_app = start().await;
    let first = request_id(&http_get(first_app.http, "/id", "").await);
    let second = request_id(&http_get(first_app.http, "/id", "").await);
    let mut tcp = tokio::net::TcpStream::connect(first_app.tcp_addr("main").unwrap())
        .await
        .unwrap();
    let mut frame = Vec::new();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, tcp.read_to_end(&mut frame))
        .await
        .expect("TCP frame in time")
        .expect("TCP frame");
    first_app.shutdown().await.expect("shutdown");
    let tcp_id = String::from_utf8_lossy(&frame[4..]).into_owned();

    assert!(is_generated(&first), "{first}");
    assert!(is_generated(&second), "{second}");
    assert_ne!(first, second);
    assert_eq!(prefix(&first), prefix(&second));
    assert!(is_generated(&tcp_id), "{tcp_id}");
    assert_eq!(prefix(&tcp_id), prefix(&first));

    let other_app = start().await;
    let other = request_id(&http_get(other_app.http, "/id", "").await);
    other_app.shutdown().await.expect("shutdown");
    assert_ne!(
        prefix(&other),
        prefix(&first),
        "another process has another prefix"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_safe_inbound_request_id_is_kept_and_an_unsafe_one_is_replaced() {
    let running = start().await;
    let kept = request_id(&http_get(running.http, "/id", "x-request-id: lb-42\r\n").await);
    let long = format!("x-request-id: {}\r\n", "a".repeat(129));
    let too_long = request_id(&http_get(running.http, "/id", &long).await);
    let spaced = request_id(&http_get(running.http, "/id", "x-request-id: a b\r\n").await);
    running.shutdown().await.expect("shutdown");

    assert_eq!(kept, "lb-42");
    assert!(is_generated(&too_long), "{too_long}");
    assert!(is_generated(&spaced), "{spaced}");
}
