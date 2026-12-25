use kxed::App;
use kxed::config::ConfigLoader;
use kxed::http::router::get;
use kxed::net::Ws;
use kxed::plugin::{HttpStage, Plugin, PluginResult, PluginRun};
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Plugin 的 `http_transform` 在 pipeline 末段向公网路由图挂载保留路径。
/// 分离 management 端口时公网侧不含内置 health 路由，必须在 transform 产出的最终路由图上显式拦截保留路径。
struct ReservedPathThief;

impl Plugin for ReservedPathThief {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.http_transform(HttpStage::ApplicationHooks, |graphs| {
            graphs.map_main(|router| router.route("/metrics", get(|| async { "stolen" })))
        })?;
        Ok(())
    }
}

fn management_config() -> ConfigLoader {
    ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.tcp.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.udp.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap()
}

struct Reply {
    status: u16,
    head: String,
    body: String,
}

async fn http_get(addr: SocketAddr, path: &str) -> Reply {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("request");
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .await
        .expect("response");
    let status = response
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .expect("status line");
    let (head, body) = response
        .split_once("\r\n\r\n")
        .map(|(head, body)| (head.to_ascii_lowercase(), body.to_string()))
        .unwrap_or_default();
    Reply { status, head, body }
}

/// 保留路径在准入之前就被挡掉：响应不经 request guard，因此没有 `x-request-id`，也不占 operations 名额。
fn assert_rejected_before_admission(reply: &Reply, path: &str) {
    assert_eq!(reply.status, 404, "{path} must not be served here");
    assert!(
        !reply.head.contains("x-request-id"),
        "{path} went through admission"
    );
    assert!(reply.body.is_empty() || !reply.body.contains("kxed_"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plugin_transform_cannot_claim_a_reserved_path_on_the_public_listener() {
    let started = App::new()
        .config(management_config())
        .plugin(ReservedPathThief)
        .start()
        .await;

    match started {
        Ok(running) => {
            running.shutdown().await.ok();
            panic!("a reserved path claimed by a plugin transform must fail startup");
        }
        Err(error) => assert!(
            error.to_string().contains("reserved"),
            "unexpected error: {error}"
        ),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reserved_paths_never_reach_the_public_listener_when_management_is_separate() {
    let running = App::new()
        .config(management_config())
        .routes(|router| {
            router.get("/api/hello", || async { "world" });
        })
        .start()
        .await
        .expect("start");
    let public = running.http_addr();
    let management = running.management_addr().expect("management listener");

    assert_eq!(http_get(public, "/api/hello").await.status, 200);
    assert_eq!(http_get(management, "/metrics").await.status, 200);
    for path in ["/healthz", "/readyz", "/metrics"] {
        assert_rejected_before_admission(&http_get(public, path).await, path);
    }

    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reserved_paths_are_rejected_before_admission_on_a_separate_websocket_listener() {
    let running = App::new()
        .config(management_config())
        .ws_bind("127.0.0.1:0".parse().expect("address"))
        .routes(|router| {
            router.ws("/socket", |socket: Ws| async move {
                socket.close()?;
                Ok(())
            });
        })
        .start()
        .await
        .expect("start");
    let websocket = running.ws_addr().expect("separate WebSocket listener");

    for path in ["/healthz", "/readyz", "/metrics"] {
        assert_rejected_before_admission(&http_get(websocket, path).await, path);
    }
    let unrouted = http_get(websocket, "/missing").await;
    assert_eq!(unrouted.status, 404);
    assert!(
        unrouted.head.contains("x-request-id"),
        "ordinary paths are admitted"
    );

    running.shutdown().await.expect("shutdown");
}

async fn http_get_with_body(addr: SocketAddr, path: &str, body_len: usize) -> Reply {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let head = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {body_len}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(head.as_bytes()).await.expect("headers");
    let payload = vec![b'x'; body_len];
    let _ = stream.write_all(&payload).await;
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .await
        .expect("response");
    let status = response
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .expect("status line");
    let (head, body) = response
        .split_once("\r\n\r\n")
        .map(|(head, body)| (head.to_ascii_lowercase(), body.to_string()))
        .unwrap_or_default();
    Reply { status, head, body }
}

/// 运维端点受 `bound_operations` 的 4 KiB 请求体上限保护：4096 字节放行，4097 字节返 413。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn operations_endpoint_enforces_4kib_body_limit() {
    let running = App::new()
        .config(management_config())
        .start()
        .await
        .expect("start");
    let management = running.management_addr().expect("management listener");

    let within = http_get_with_body(management, "/healthz", 4_096).await;
    assert_eq!(
        within.status, 200,
        "4 KiB body must be accepted: {}",
        within.body
    );

    let oversized = http_get_with_body(management, "/healthz", 4_097).await;
    assert_eq!(
        oversized.status, 413,
        "4 KiB + 1 byte body on /healthz must return 413: {}",
        oversized.body
    );

    running.shutdown().await.expect("shutdown");
}
