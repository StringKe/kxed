#[cfg(feature = "auth")]
#[test]
fn auth_is_constructible_through_the_facade() {
    let _app = kxed::App::new().plugin(kxed::plugins::auth::AuthPlugin::new());
}

#[cfg(feature = "authz")]
#[test]
fn authz_is_constructible_through_the_facade() {
    let _app = kxed::App::new()
        .plugin(kxed::plugins::auth::AuthPlugin::new())
        .plugin(kxed::plugins::authz::AuthorizationPlugin::new());
}

#[cfg(feature = "cache")]
#[test]
fn cache_is_constructible_through_the_facade() {
    let _app = kxed::App::new().plugin(kxed::plugins::cache::CachePlugin::new());
}

#[cfg(feature = "livecell")]
#[test]
fn livecell_is_constructible_through_the_facade() {
    let plugin = kxed::plugins::livecell::LivecellPlugin::new()
        .page("/counter", Counter::default)
        .expect("register Livecell page");
    let _app = kxed::App::new().plugin(plugin);
}

#[cfg(feature = "livecell")]
#[derive(Default)]
struct Counter;

#[cfg(feature = "livecell")]
impl kxed::plugins::livecell::LiveComponent for Counter {
    fn event<'a>(
        &'a mut self,
        _event: kxed::plugins::livecell::ComponentEvent,
        _context: &'a mut kxed::plugins::livecell::EventContext<'_>,
    ) -> kxed::plugins::livecell::ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(
        &self,
        _context: kxed::plugins::livecell::RenderContext<'_>,
    ) -> kxed::plugins::livecell::Html {
        kxed::plugins::livecell::Html::trusted("<div>counter</div>")
    }
}

#[cfg(feature = "redis")]
#[test]
fn redis_is_constructible_through_the_facade() {
    let _app = kxed::App::new().plugin(kxed::plugins::redis::RedisPlugin::new());
}

#[cfg(feature = "security")]
#[test]
fn security_is_constructible_through_the_facade() {
    let _app = kxed::App::new().plugin(kxed::plugins::security::SecurityPlugin::new());
}

#[cfg(feature = "session-memory")]
#[test]
fn memory_session_is_constructible_through_the_facade() {
    let _app = kxed::App::new().plugin(kxed::plugins::session::SessionPlugin::new());
}

#[cfg(feature = "session-redis")]
#[test]
fn redis_session_is_constructible_through_the_facade() {
    let _app = kxed::App::new()
        .plugin(kxed::plugins::redis::RedisPlugin::new())
        .plugin(kxed::plugins::session::SessionPlugin::redis());
}

#[cfg(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
))]
#[test]
fn seaorm_is_constructible_through_the_facade() {
    let _app = kxed::App::new().plugin(kxed::plugins::seaorm::SeaOrmPlugin::new());
}

#[cfg(feature = "security")]
async fn official_plugin_request(addr: std::net::SocketAddr, path: &str) -> (u16, String, String) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .expect("HTTP connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("HTTP request");
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .await
        .expect("HTTP response");
    let response = String::from_utf8_lossy(&response).into_owned();
    let status = response
        .lines()
        .next()
        .expect("HTTP status")
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let (head, body) = response
        .split_once("\r\n\r\n")
        .map(|(head, body)| (head.to_lowercase(), body.to_string()))
        .unwrap_or((response.to_lowercase(), String::new()));
    (status, head, body)
}

#[cfg(feature = "security")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn security_transforms_reach_business_routes_but_not_framework_operations_endpoints() {
    let running = kxed::App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().expect("runtime config"))
        .plugin(kxed::plugins::security::SecurityPlugin::new())
        .routes(|router| {
            router.get("/api/hello", || async { "world" });
        })
        .start()
        .await
        .expect("start");
    assert!(running
        .plugin_statuses()
        .iter()
        .all(|status| status.ready && status.failure_count == 0));

    let (status, head, body) = official_plugin_request(running.http, "/api/hello").await;
    assert_eq!(status, 200);
    assert_eq!(body, "world");
    assert!(head.contains("content-security-policy:"), "{head}");

    let (status, head, _) = official_plugin_request(running.http, "/healthz").await;
    assert_eq!(status, 200);
    assert!(!head.contains("content-security-policy:"), "{head}");
    assert!(head.contains("x-request-id:"), "{head}");

    running.shutdown().await.expect("shutdown");
}
