use super::HttpClient;
use crate::search::SearchError;
use reqwest::Method;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

/// 只统计本 crate 某一级别的日志条数。日志限频窗口是进程级的，断言日志的用例放在这里，集成测试里其他用例的同类失败不会先占掉窗口。
struct EventCount {
    level: Level,
    count: Arc<AtomicUsize>,
}

impl Subscriber for EventCount {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() == self.level && metadata.target().starts_with("kxed_plugins::search")
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, _: &Event<'_>) {
        self.count.fetch_add(1, Ordering::SeqCst);
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

fn count(level: Level) -> (tracing::subscriber::DefaultGuard, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    let subscriber = EventCount {
        level,
        count: count.clone(),
    };
    let guard = tracing::subscriber::set_default(subscriber);
    kxed_core::testing::pin_callsite_interest();
    (guard, count)
}

/// 按顺序给每个连接回一段原样的 HTTP 回包，回完即关闭连接。
fn serve(replies: Vec<&'static str>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for (reply, stream) in replies.into_iter().zip(listener.incoming()) {
            let mut stream = stream.unwrap();
            let mut head = Vec::new();
            let mut byte = [0; 1];
            while !head.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).unwrap();
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .map_or(0, |value| value.trim().parse().unwrap());
            let mut body = vec![0; length];
            stream.read_exact(&mut body).unwrap();
            stream.write_all(reply.as_bytes()).unwrap();
        }
    });
    url
}

fn client(url: &str) -> HttpClient {
    HttpClient::new("typesense", url, None, Duration::from_secs(5)).unwrap()
}

/// 密码包含 `@` 时 URL 写作 `%40`；Basic 认证头携带解码后的凭据明文，请求基址已剥离凭据。
#[test]
fn url_credentials_are_percent_decoded_into_basic_auth() {
    use base64::Engine as _;
    let client = HttpClient::new(
        "elasticsearch",
        "https://ela%73tic:p%40ss%3Aword@es.example:9200",
        None,
        Duration::from_secs(5),
    )
    .unwrap();
    let token = base64::engine::general_purpose::STANDARD.encode("elastic:p@ss:word");
    let header = client.auth.expect("basic auth from the url");
    assert_eq!(header.to_str().unwrap(), format!("Basic {token}"));
    assert_eq!(client.base.as_str(), "https://es.example:9200/");
}

#[tokio::test]
async fn a_reply_cut_off_mid_body_is_unavailable_and_logged() {
    let url = serve(vec![
        "HTTP/1.1 200 OK\r\ncontent-length: 100\r\nconnection: close\r\n\r\n{\"a\"",
    ]);
    let (_guard, warnings) = count(Level::WARN);
    let client = client(&url);
    let builder = client.request(Method::GET, "probe").unwrap();
    let reply = client.raw::<Value>(builder, "probe").await;
    assert_eq!(reply.unwrap_err(), SearchError::Unavailable);
    assert_eq!(warnings.load(Ordering::SeqCst), 1);
}

/// 404 与 409 交给调用方判断，不写 `warn`，预期内的探测不占掉真实拒绝的限频窗口。
#[tokio::test]
async fn not_found_and_conflict_replies_are_not_logged() {
    let url = serve(vec![
        "HTTP/1.1 404 Not Found\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}",
        "HTTP/1.1 409 Conflict\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}",
    ]);
    let (_guard, warnings) = count(Level::WARN);
    let client = client(&url);
    let builder = client.request(Method::GET, "probe").unwrap();
    let reply = client.raw::<Value>(builder, "probe").await.unwrap();
    assert!(matches!(reply, super::Reply::NotFound), "{reply:?}");
    let builder = client.request(Method::GET, "probe").unwrap();
    let reply = client.raw::<Value>(builder, "probe").await.unwrap();
    assert!(matches!(reply, super::Reply::Conflict), "{reply:?}");
    assert_eq!(warnings.load(Ordering::SeqCst), 0);
}

/// Typesense 导入不走 JSON 回包解析，被拒的凭据同样记 `error` 日志。
#[cfg(feature = "search-typesense")]
#[tokio::test]
async fn a_typesense_import_with_rejected_credentials_logs_an_error() {
    use crate::search::{IndexOperation, IndexWriter, TypesenseEngine};
    let url = serve(vec![
        "HTTP/1.1 401 Unauthorized\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}",
    ]);
    let (_guard, errors) = count(Level::ERROR);
    let engine = TypesenseEngine::new(&url, "key", Duration::from_secs(5)).unwrap();
    let ops = vec![IndexOperation::Upsert {
        key: "1".into(),
        version: 1,
        document: serde_json::json!({"title": "a"}),
    }];
    let written = engine.upsert_batch("docs", ops).await;
    assert_eq!(written, Err(SearchError::Unavailable));
    assert_eq!(errors.load(Ordering::SeqCst), 1);
}
