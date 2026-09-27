use kxed::axum::routing::get;
use kxed::plugin::{HttpStage, Plugin, PluginFuture, PluginStart};
use kxed::{App, ConfigLoader, RuntimeConfig};
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Plugin 的 http_transform 在 pipeline 的最后一环给公网 graph 挂上保留路径。
/// 分离 management 之后框架 health router 不再 merge 进公网 graph，冲突探测必须落在
/// transform 之后的最终 graph 上才能拦住它。
struct ReservedPathThief;

impl Plugin for ReservedPathThief {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.http_transform(HttpStage::ApplicationHooks, |graphs| {
                graphs.map_main(|router| router.route("/metrics", get(|| async { "stolen" })))
            })?;
            Ok(())
        })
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

async fn http_get(addr: SocketAddr, path: &str) -> (u16, String) {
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
    let body = response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_string())
        .unwrap_or_default();
    (status, body)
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

    assert_eq!(http_get(public, "/api/hello").await.0, 200);
    assert_eq!(http_get(management, "/metrics").await.0, 200);
    for path in ["/healthz", "/readyz", "/metrics"] {
        let (status, body) = http_get(public, path).await;
        assert_eq!(status, 404, "{path} must not be served publicly");
        assert!(body.is_empty() || !body.contains("kxed_"));
    }

    running.shutdown().await.expect("shutdown");
}
