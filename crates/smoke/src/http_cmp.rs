use axum::routing::get;
use axum::Router;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;

async fn hit(addr: std::net::SocketAddr, path: &str, n: u32) -> f64 {
    let t0 = Instant::now();
    for _ in 0..n {
        let mut s = tokio::net::TcpStream::connect(addr).await.expect("c");
        let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
        s.write_all(req.as_bytes()).await.ok();
        let mut buf = Vec::new();
        let _ = tokio::io::AsyncReadExt::read_to_end(&mut s, &mut buf).await;
    }
    n as f64 / t0.elapsed().as_secs_f64()
}

#[tokio::main]
async fn main() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let axum_addr = listener.local_addr().unwrap();
    let app = Router::new().route("/hi", get(|| async { "hello-axum" }));
    tokio::spawn(async move {
        axum::serve(listener, app).await.ok();
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    let axum_rps = hit(axum_addr, "/hi", 200).await;
    println!("AXUM {axum_rps:.1}");

    std::env::set_var("HTTP_BIND", "127.0.0.1:0");
    std::env::set_var("CLUSTER_BIND", "127.0.0.1:0");
    std::env::set_var("GOSSIP_BIND", "127.0.0.1:0");
    let running = kxed::App::new()
        .routes(|r| {
            r.route("/hi", get(|| async { "hello-kxed" }));
        })
        .start()
        .await
        .expect("start");
    tokio::time::sleep(Duration::from_millis(50)).await;
    let kxed_rps = hit(running.http, "/hi", 200).await;
    println!("KXED {kxed_rps:.1}");
    let ratio = kxed_rps / axum_rps;
    println!("RATIO {ratio:.3}");
    if ratio < 0.5 {
        eprintln!("FAIL http ratio {ratio}");
        std::process::exit(1);
    }
    println!("HTTP-CMP PASS");
}
