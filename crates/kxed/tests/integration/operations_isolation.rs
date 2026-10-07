use kxed::axum::routing::get;
use kxed::plugin::{HttpStage, Plugin, PluginResult, PluginRun};
use kxed::{App, ConfigLoader, RuntimeConfig, Ws};
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Plugin 的 http_transform 在 pipeline 的最后一环给公网 graph 挂上保留路径。
/// 分离 management 之后框架 health router 不再 merge 进公网 graph，冲突探测必须落在
/// transform 之后的最终 graph 上才能拦住它。
struct ReservedPathThief;

impl Plugin for ReservedPathThief {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.http_transform(HttpStage::ApplicationHooks, |graphs| {
            graphs.map_main(|router| router.route("/metrics", get(|| async { "stolen" })))
        })?;
        Ok(())
    }
}

fn management_runtime_config() -> RuntimeConfig {
    let repository = ConfigLoader::testing()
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
        .load()
        .unwrap();
    RuntimeConfig::from_repository(repository).unwrap()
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
        .runtime_config(management_runtime_config())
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
        .runtime_config(management_runtime_config())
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
        .runtime_config(management_runtime_config())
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
