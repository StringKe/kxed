use super::Sample;
use futures_util::future::try_join_all;
use kxed::App;
use kxed::config::ConfigLoader;
use kxed_bench::{authz, http, resources};
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

pub(super) async fn run(mode: &str) -> Result<Sample, String> {
    let connections: usize = std::env::var("KXED_BENCH_GATES_HTTP_CONTROL_CONNECTIONS")
        .map_err(|error| error.to_string())?
        .parse()
        .map_err(|_| "invalid HTTP connection count")?;
    let start: u64 = std::env::var("KXED_BENCH_GATES_HTTP_CONTROL_START")
        .map_err(|error| error.to_string())?
        .parse()
        .map_err(|_| "invalid HTTP barrier")?;
    if ![1, 16].contains(&connections) {
        return Err("unsupported HTTP connection count".into());
    }
    let bind = SocketAddr::new(kxed_bench::launch::bind_host()?, 0);
    match mode {
        "kxed" => {
            let running = App::new()
                .config(config(false)?)
                .http_bind(bind)
                .routes(|routes| {
                    routes.route("/capacity", kxed::http::get(|| async { "ok" }));
                })
                .start()
                .await
                .map_err(|error| error.to_string())?;
            let result = measure(
                running.http_addr(),
                connections,
                start,
                http::CAPACITY_REQUEST,
            )
            .await;
            running
                .shutdown()
                .await
                .map_err(|error| error.to_string())?;
            result
        }
        "raw" => {
            let listener = tokio::net::TcpListener::bind(bind)
                .await
                .map_err(|error| error.to_string())?;
            let addr = listener.local_addr().map_err(|error| error.to_string())?;
            let (stop, mut stopped) = tokio::sync::oneshot::channel::<()>();
            let server = tokio::spawn(async move {
                const REPLY: &[u8] =
                    b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: keep-alive\r\n\r\nok";
                loop {
                    tokio::select! {
                        _ = &mut stopped => return Ok::<(), std::io::Error>(()),
                        accepted = listener.accept() => {
                            let (stream, _) = accepted?;
                            let _ = stream.set_nodelay(true);
                            tokio::spawn(async move {
                                let mut reader = BufReader::new(stream);
                                let mut line = String::with_capacity(256);
                                loop {
                                    line.clear();
                                    if matches!(reader.read_line(&mut line).await, Ok(0) | Err(_)) {
                                        return;
                                    }
                                    loop {
                                        line.clear();
                                        if matches!(reader.read_line(&mut line).await, Ok(0) | Err(_)) {
                                            return;
                                        }
                                        if line == "\r\n" {
                                            break;
                                        }
                                    }
                                    if reader.get_mut().write_all(REPLY).await.is_err() {
                                        return;
                                    }
                                }
                            });
                        }
                    }
                }
            });
            let result = measure(addr, connections, start, http::CAPACITY_REQUEST).await;
            let _ = stop.send(());
            server
                .await
                .map_err(|error| error.to_string())?
                .map_err(|error| error.to_string())?;
            result
        }
        "kxed-authz" => {
            let running = App::new()
                .config(config(true)?)
                .http_bind(bind)
                .routes(|routes| {
                    routes.route("/capacity", kxed::http::get(|| async { "ok" }));
                })
                .plugin(kxed::plugins::auth::AuthPlugin::new())
                .start()
                .await
                .map_err(|error| error.to_string())?;
            let request = authz::bearer_capacity_request()?;
            let result = measure(running.http_addr(), connections, start, &request).await;
            running
                .shutdown()
                .await
                .map_err(|error| error.to_string())?;
            result
        }
        _ => Err("unsupported HTTP server".into()),
    }
}

/// `kxed-authz` 与 `kxed` 共用基础配置与路由，只多出认证、授权中间件和 Authorization 请求头，同轮两者之差即鉴权开销。
fn config(authz: bool) -> Result<ConfigLoader, String> {
    let mut loader = kxed_bench::launch::bare_kxed_loader()?;
    if authz {
        for (key, value) in authz::overrides(true) {
            loader = loader
                .with_override(key, value)
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(loader)
}

async fn measure(
    addr: SocketAddr,
    connections: usize,
    start: u64,
    request: &[u8],
) -> Result<Sample, String> {
    http::run_request(addr, Duration::from_millis(100), request).await?;
    if kxed_bench::epoch_ms() >= start {
        return Err("HTTP worker missed its start barrier".into());
    }
    kxed_bench::wait_until_epoch(start).await;
    let before = resources::capture()?;
    let started = Instant::now();
    let results = try_join_all(
        (0..connections).map(|_| http::run_request(addr, Duration::from_secs(1), request)),
    )
    .await?;
    let elapsed_seconds = started.elapsed().as_secs_f64();
    let after = resources::capture()?;
    Ok(Sample {
        pid: after.pid,
        requests: results.into_iter().sum(),
        elapsed_seconds,
        cpu_seconds: (after.cpu_micros - before.cpu_micros) as f64 / 1_000_000.0,
        peak_rss_bytes: after.peak_rss_bytes,
    })
}
