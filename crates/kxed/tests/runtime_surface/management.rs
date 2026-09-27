use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn management_listener_isolates_metrics_and_health_from_public_http() {
    let runtime = test_runtime_config(true, true, true);
    let running = App::new()
        .runtime_config(runtime)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .management_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/api/hello", || async { "world" });
        })
        .start()
        .await
        .expect("start");
    let public_addr = running.http_addr();
    let mgmt_addr = running
        .management_addr()
        .expect("management listener should be bound");

    assert_eq!(http_get(public_addr, "/api/hello").await.0, 200);

    let (mgmt_health_code, mgmt_health_body) = http_get(mgmt_addr, "/healthz").await;
    assert_eq!(mgmt_health_code, 200);
    assert_eq!(mgmt_health_body, "ok");

    let (mgmt_ready_code, mgmt_ready_body) = http_get(mgmt_addr, "/readyz").await;
    assert_eq!(mgmt_ready_code, 200);
    assert_eq!(mgmt_ready_body, "ready");

    let (mgmt_metrics_code, mgmt_metrics_body) = http_get(mgmt_addr, "/metrics").await;
    assert_eq!(mgmt_metrics_code, 200);
    assert!(mgmt_metrics_body.contains("kxed_"));

    let (pub_health_code, _) = http_get(public_addr, "/healthz").await;
    assert_ne!(pub_health_code, 200);

    let (pub_ready_code, _) = http_get(public_addr, "/readyz").await;
    assert_ne!(pub_ready_code, 200);

    let (pub_metrics_code, _) = http_get(public_addr, "/metrics").await;
    assert_ne!(pub_metrics_code, 200);

    running.shutdown().await.expect("shutdown");
}

async fn http_request(
    addr: std::net::SocketAddr,
    request_line: &str,
    body: &str,
) -> (u16, String, String) {
    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .expect("HTTP connect");
    let request = format!(
        "{request_line} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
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
        .map(|(head, body)| (head.to_string(), body.to_string()))
        .unwrap_or((response.clone(), String::new()));
    (status, head.to_lowercase(), body)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn probes_on_the_business_port_survive_a_full_connection_limit() {
    let running = App::new()
        .runtime_config(test_runtime_config_with_http_limit(1))
        .routes(|router| {
            router.get("/api/hello", || async { "world" });
        })
        .start()
        .await
        .expect("start");
    let http = running.http_addr();
    // max_in_flight = 1 时业务端口的普通连接名额是 2，两条空闲连接即占满。
    let first = tokio::net::TcpStream::connect(http).await.expect("connect");
    let second = tokio::net::TcpStream::connect(http).await.expect("connect");

    assert_eq!(http_get(http, "/healthz").await, (200, "ok".to_owned()));
    assert_eq!(http_get(http, "/readyz").await, (200, "ready".to_owned()));
    assert_eq!(http_get(http, "/api/hello").await.0, 503);

    drop((first, second));
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn management_requests_carry_the_same_request_tracking_as_public_operations() {
    let running = App::new()
        .runtime_config(test_runtime_config(true, true, true))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .management_bind("127.0.0.1:0".parse().unwrap())
        .start()
        .await
        .expect("start");
    let mgmt_addr = running.management_addr().expect("management listener");

    let (status, head, body) = http_request(mgmt_addr, "GET /metrics", "").await;
    assert_eq!(status, 200);
    assert!(head.contains("x-request-id:"), "{head}");
    assert!(body.contains("kxed_http_operations_limit"), "{body}");

    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn operations_endpoints_reject_oversized_request_bodies() {
    let running = App::new()
        .runtime_config(test_runtime_config(true, true, true))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .management_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/api/hello", || async { "world" });
        })
        .start()
        .await
        .expect("start");
    let mgmt_addr = running.management_addr().expect("management listener");
    let oversized = "x".repeat(8 * 1024);

    let (status, _, _) = http_request(mgmt_addr, "POST /healthz", &oversized).await;
    assert_eq!(status, 413);

    let (status, _, _) = http_request(mgmt_addr, "POST /healthz", "small").await;
    assert_eq!(status, 405);

    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn public_operations_endpoints_are_bounded_without_a_management_listener() {
    let running = App::new()
        .runtime_config(test_runtime_config(true, true, true))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .start()
        .await
        .expect("start");
    let public_addr = running.http_addr();

    let (status, _, body) = http_request(public_addr, "GET /metrics", "").await;
    assert_eq!(status, 200);
    assert!(body.contains("kxed_placement_readiness"), "{body}");
    assert!(body.contains("kxed_connection_wire_drop_total"), "{body}");

    let oversized = "x".repeat(8 * 1024);
    let (status, _, _) = http_request(public_addr, "POST /metrics", &oversized).await;
    assert_eq!(status, 413);

    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn background_processes_keep_operations_endpoints_on_the_public_listener() {
    let running = App::new()
        .runtime_config(test_runtime_config(false, true, true))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .management_bind("127.0.0.1:0".parse().unwrap())
        .start()
        .await
        .expect("start");
    let public_addr = running.http_addr();
    let mgmt_addr = running.management_addr().expect("management listener");

    for addr in [public_addr, mgmt_addr] {
        let (status, body) = http_get(addr, "/healthz").await;
        assert_eq!(status, 200);
        assert_eq!(body, "ok");
        let (status, body) = http_get(addr, "/metrics").await;
        assert_eq!(status, 200);
        assert!(body.contains("kxed_"), "{body}");
    }

    running.shutdown().await.expect("shutdown");
}

/// text format 0.0.4 按 family 成组解析：样本前必须有自己 family 的 `# TYPE`，同一 family 不能在别处再出现。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn metrics_exposition_groups_every_sample_under_its_type_line() {
    let running = App::new()
        .runtime_config(test_runtime_config(true, true, true))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/api/hello", || async { "world" });
        })
        .start()
        .await
        .expect("start");
    assert_eq!(http_get(running.http_addr(), "/api/hello").await.0, 200);
    let (status, body) = http_get(running.http_addr(), "/metrics").await;
    assert_eq!(status, 200);

    let mut typed = std::collections::HashSet::new();
    let mut current: Option<(&str, &str)> = None;
    let mut violations = Vec::new();
    for line in body.lines() {
        if let Some(declaration) = line.strip_prefix("# TYPE ") {
            let (family, kind) = declaration.split_once(' ').expect("TYPE line has a kind");
            if !typed.insert(family) {
                violations.push(format!("family {family} is declared twice"));
            }
            current = Some((family, kind));
            continue;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let sample = line.split(['{', ' ']).next().unwrap();
        let belongs = current.is_some_and(|(family, kind)| {
            sample == family
                || (matches!(kind, "histogram" | "summary")
                    && ["_bucket", "_sum", "_count"]
                        .iter()
                        .any(|suffix| sample.strip_suffix(suffix) == Some(family)))
        });
        if !belongs {
            violations.push(format!("`{line}` under {current:?}"));
        }
    }
    assert!(
        violations.is_empty(),
        "samples outside their own TYPE group:\n{}",
        violations.join("\n")
    );

    running.shutdown().await.expect("shutdown");
}
