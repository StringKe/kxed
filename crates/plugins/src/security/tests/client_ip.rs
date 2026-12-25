use super::support::{TestApp, body_text, from_peer, repository, secured};
use crate::security::{SecurityConfig, SecurityMetrics, SecurityPlugin};
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::routing::get;
use kxed_core::plugin::{Plugin, PluginManager, ProcessLocalProbe};
use kxed_core::{ClientIp, ConfigLoader, ConfigRepository};
use serde_json::{Value, json};
use std::net::IpAddr;
use tower::ServiceExt;

fn echo() -> Router {
    Router::new().route(
        "/",
        get(|ClientIp(ip): ClientIp| async move { ip.to_string() }),
    )
}

fn behind(proxies: Value, strict: bool) -> ConfigRepository {
    let mut overrides = vec![
        ("security.trusted_proxy.policy", json!("forwarded_headers")),
        ("security.trusted_proxy.cidrs", proxies),
        ("security.trusted_proxy.rate_key_buckets", json!(65_536)),
    ];
    if strict {
        overrides.push(("security.rate_limit.requests_per_second", json!(1)));
        overrides.push(("security.rate_limit.burst", json!(1)));
    }
    repository(&overrides)
}

fn via(peer: [u8; 4], header: &str, value: &str) -> Request<Body> {
    let request = Request::get("/").header(header, value).body(Body::empty());
    from_peer(request.unwrap(), IpAddr::from(peer))
}

async fn call(router: &Router, request: Request<Body>) -> (StatusCode, String) {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    (status, body_text(response.into_body()).await)
}

/// 两跳部署：伪造的最左项不读取，限流 key 与 handler 看到的都是第一个不可信地址。
#[tokio::test]
async fn multi_hop_chains_skip_trusted_proxies_and_ignore_spoofed_entries() {
    let mut app = secured(behind(json!(["10.0.0.0/8"]), true), echo(), None).await;
    let first = via(
        [10, 0, 0, 2],
        "x-forwarded-for",
        "6.6.6.6, 203.0.113.7, 10.0.0.5",
    );
    assert_eq!(
        call(&app.http, first).await,
        (StatusCode::OK, "203.0.113.7".into())
    );
    let spoofed = via(
        [10, 0, 0, 2],
        "x-forwarded-for",
        "1.1.1.1, 203.0.113.7, 10.0.0.5",
    );
    assert_eq!(
        call(&app.http, spoofed).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    let other = via([10, 0, 0, 3], "x-forwarded-for", "203.0.113.8, 10.0.0.5");
    assert_eq!(
        call(&app.http, other).await,
        (StatusCode::OK, "203.0.113.8".into())
    );
    let forwarded = via(
        [10, 0, 0, 2],
        "forwarded",
        "for=6.6.6.6, for=198.51.100.4, for=10.0.0.5",
    );
    assert_eq!(
        call(&app.http, forwarded).await,
        (StatusCode::OK, "198.51.100.4".into())
    );
    assert_eq!(forwarded_header_ignore_total(&app), 0);
    app.manager.shutdown().await.unwrap();
}

/// 对端不在可信网段时转发头由客户端自己写：忽略它，换一个头值也拿不到新额度。
#[tokio::test]
async fn an_untrusted_peer_is_the_client_whatever_headers_it_sends() {
    let mut app = secured(behind(json!(["10.0.0.0/8", "::1"]), true), echo(), None).await;
    let direct = via([192, 0, 2, 9], "x-forwarded-for", "203.0.113.9");
    assert_eq!(
        call(&app.http, direct).await,
        (StatusCode::OK, "192.0.2.9".into())
    );
    let rotated = via([192, 0, 2, 9], "x-forwarded-for", "203.0.113.10");
    assert_eq!(
        call(&app.http, rotated).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(forwarded_header_ignore_total(&app), 2);
    app.manager.shutdown().await.unwrap();
}

fn forwarded_header_ignore_total(app: &TestApp) -> u64 {
    let state = app.manager.app_state();
    state
        .require::<SecurityMetrics>()
        .unwrap()
        .forwarded_header_ignore_total()
}

#[tokio::test]
async fn without_cidrs_the_peer_is_the_single_trusted_proxy_and_other_policies_use_the_peer() {
    let mut app = secured(behind(json!([]), false), echo(), None).await;
    let chain = via([10, 0, 0, 2], "x-forwarded-for", "203.0.113.7, 10.0.0.5");
    assert_eq!(
        call(&app.http, chain).await,
        (StatusCode::OK, "10.0.0.5".into())
    );
    app.manager.shutdown().await.unwrap();
    for policy in ["unset", "peer"] {
        let config = repository(&[("security.trusted_proxy.policy", json!(policy))]);
        let mut app = secured(config, echo(), None).await;
        let spoofed = via([192, 0, 2, 9], "x-forwarded-for", "203.0.113.7");
        assert_eq!(
            call(&app.http, spoofed).await,
            (StatusCode::OK, "192.0.2.9".into()),
            "{policy}"
        );
        app.manager.shutdown().await.unwrap();
    }
}

#[test]
fn cidrs_accept_networks_and_bare_addresses_and_reject_without_echoing_values() {
    let accepted = behind(
        json!(["10.0.0.0/8", " 192.0.2.1 ", "2001:db8::/32", "::1"]),
        false,
    );
    let config = accepted.config::<SecurityConfig>().unwrap();
    assert_eq!(config.trusted_proxy.networks().unwrap().len(), 4);
    assert_eq!(config.trusted_proxy.cidr_set().unwrap().len(), 4);
    let error = behind(json!(["10.0.0.0/8", "secret-proxy.internal"]), false)
        .config::<SecurityConfig>()
        .err()
        .expect("an entry that is neither an IP nor a CIDR fails closed")
        .to_string();
    assert!(error.contains("trusted_proxy.cidrs[1]"), "{error}");
    assert!(!error.contains("secret-proxy"), "{error}");
    let cloudfront_and_vpc = cloudfront_vpc_cidrs();
    assert!(cloudfront_and_vpc.len() > 200);
    let accepted_large = behind(json!(cloudfront_and_vpc), false)
        .config::<SecurityConfig>()
        .unwrap();
    assert_eq!(
        accepted_large.trusted_proxy.cidr_set().unwrap().len(),
        cloudfront_and_vpc.len()
    );
    let too_many = (0..1_025_u32)
        .map(|index| format!("10.{}.{}.0/24", index / 256, index % 256))
        .collect::<Vec<_>>();
    let error = behind(json!(too_many), false)
        .config::<SecurityConfig>()
        .err()
        .unwrap();
    assert!(error.to_string().contains("at most 1024"), "{error}");
    for policy in ["unset", "peer"] {
        let error = repository(&[
            ("security.trusted_proxy.policy", json!(policy)),
            ("security.trusted_proxy.cidrs", json!(["10.0.0.0/8"])),
        ])
        .config::<SecurityConfig>()
        .err()
        .expect("cidrs without forwarded_headers would be silently ignored");
        assert!(error.to_string().contains("forwarded_headers"), "{error}");
    }
}

#[test]
fn cidrs_layer_defaults_file_and_env() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/security.toml"),
        "[trusted_proxy]\npolicy = \"forwarded_headers\"\ncidrs = [\"10.0.0.0/8\"]\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__SECURITY__TRUSTED_PROXY__CIDRS=172.16.0.0/12,192.168.0.0/16\n",
    )
    .unwrap();
    let cidrs = |loader: ConfigLoader| {
        let config = loader.load().unwrap().config::<SecurityConfig>().unwrap();
        config.trusted_proxy.cidrs.clone()
    };
    let loader = || ConfigLoader::testing().root(root.path());
    assert!(cidrs(loader()).is_empty());
    assert_eq!(cidrs(loader().read_files(true)), ["10.0.0.0/8"]);
    assert_eq!(
        cidrs(loader().read_files(true).read_dotenv(true)),
        ["172.16.0.0/12", "192.168.0.0/16"]
    );
}

/// 同一份错误配置在 `config check` 预检与启动里给出同一句结论。
#[tokio::test]
async fn the_config_check_and_startup_reject_the_same_cidrs() {
    let invalid = || behind(json!(["10.0.0.0/8", "proxy-secret"]), false);
    let checked = SecurityPlugin::check_type_config(&ProcessLocalProbe::new(invalid(), Vec::new()))
        .expect_err("the check rejects an unparsable entry")
        .to_string();
    assert!(checked.contains("trusted_proxy.cidrs[1]"), "{checked}");
    let mut manager = PluginManager::new();
    manager.provide_framework_state(invalid()).unwrap();
    manager.register(SecurityPlugin::new()).unwrap();
    let error = manager.boot().await.expect_err("startup fails closed");
    assert!(error.is_configuration(), "{error}");
    assert!(error.to_string().contains(&checked), "{error}");
    assert!(!error.to_string().contains("proxy-secret"), "{error}");
}

/// CloudFront(15.158.218.104) -> nginx(127.0.0.1) -> kxed：配置 `client_ip_header = "CloudFront-Viewer-Address"` 后，
/// 授信回环对端精准还原 `ip:port` / `[ipv6]:port` 中的访客真实 IP，非授信对端伪造头被严格忽略。
#[tokio::test]
async fn cloudfront_viewer_address_with_port_restores_real_client_ip_only_from_trusted_peer() {
    let repo = repository(&[
        ("security.trusted_proxy.policy", json!("forwarded_headers")),
        ("security.trusted_proxy.cidrs", json!(["127.0.0.1/32"])),
        (
            "security.trusted_proxy.client_ip_header",
            json!("CloudFront-Viewer-Address"),
        ),
        ("security.trusted_proxy.rate_key_buckets", json!(65_536)),
    ]);
    let mut app = secured(repo, echo(), None).await;

    let trusted_v4 = from_peer(
        Request::get("/")
            .header("x-forwarded-for", "87.200.63.144, 15.158.218.104")
            .header("cloudfront-viewer-address", "87.200.63.144:54321")
            .body(Body::empty())
            .unwrap(),
        IpAddr::from([127, 0, 0, 1]),
    );
    assert_eq!(
        call(&app.http, trusted_v4).await,
        (StatusCode::OK, "87.200.63.144".into())
    );

    let trusted_v6 = from_peer(
        Request::get("/")
            .header("cloudfront-viewer-address", "[2001:db8::9]:54321")
            .body(Body::empty())
            .unwrap(),
        IpAddr::from([127, 0, 0, 1]),
    );
    assert_eq!(
        call(&app.http, trusted_v6).await,
        (StatusCode::OK, "2001:db8::9".into())
    );

    let spoofed = from_peer(
        Request::get("/")
            .header("x-forwarded-for", "87.200.63.144, 15.158.218.104")
            .header("cloudfront-viewer-address", "87.200.63.144:54321")
            .body(Body::empty())
            .unwrap(),
        IpAddr::from([198, 51, 100, 77]),
    );
    assert_eq!(
        call(&app.http, spoofed).await,
        (StatusCode::OK, "198.51.100.77".into())
    );
    app.manager.shutdown().await.unwrap();
}

/// 回环直连且无任何转发头时按对端回环 IP 放行；携带转发头却缺 `client_ip_header` 或非回环代理缺头时仍返回 503。
#[tokio::test]
async fn loopback_direct_allows_without_headers_and_proxied_missing_header_fails_closed() {
    let repo = repository(&[
        ("security.trusted_proxy.policy", json!("forwarded_headers")),
        (
            "security.trusted_proxy.cidrs",
            json!(["127.0.0.1/32", "::1/128", "10.0.0.0/8"]),
        ),
        (
            "security.trusted_proxy.client_ip_header",
            json!("X-Real-IP"),
        ),
        ("security.trusted_proxy.rate_key_buckets", json!(65_536)),
    ]);
    let routes = Router::new()
        .route(
            "/health",
            get(|ClientIp(ip): ClientIp| async move { ip.to_string() }),
        )
        .route(
            "/_mesh/v1",
            get(|ClientIp(ip): ClientIp| async move { ip.to_string() }),
        );
    let mut app = secured(repo, routes, None).await;

    for (path, peer, expected) in [
        ("/health", "127.0.0.1", "127.0.0.1"),
        ("/_mesh/v1", "127.0.0.1", "127.0.0.1"),
        ("/health", "::1", "::1"),
    ] {
        let req = from_peer(
            Request::get(path).body(Body::empty()).unwrap(),
            peer.parse::<IpAddr>().unwrap(),
        );
        assert_eq!(
            call(&app.http, req).await,
            (StatusCode::OK, expected.into()),
            "{path} from {peer}"
        );
    }

    // 携带 X-Forwarded-For 或 Forwarded 却缺 X-Real-IP 时仍严格 fail-closed 返回 503。
    for (header, value) in [
        ("x-forwarded-for", "203.0.113.10"),
        ("forwarded", "for=203.0.113.10"),
    ] {
        let req = from_peer(
            Request::get("/health")
                .header(header, value)
                .body(Body::empty())
                .unwrap(),
            IpAddr::from([127, 0, 0, 1]),
        );
        assert_eq!(
            call(&app.http, req).await.0,
            StatusCode::SERVICE_UNAVAILABLE,
            "{header} without X-Real-IP"
        );
    }

    // nginx 反代携带合法 X-Real-IP 时照旧还原客户端真实 IP。
    let proxied = from_peer(
        Request::get("/health")
            .header("x-forwarded-for", "203.0.113.10, 127.0.0.1")
            .header("x-real-ip", "203.0.113.10")
            .body(Body::empty())
            .unwrap(),
        IpAddr::from([127, 0, 0, 1]),
    );
    assert_eq!(
        call(&app.http, proxied).await,
        (StatusCode::OK, "203.0.113.10".into())
    );

    // 非回环可信代理不带任何转发头时仍 fail-closed 返回 503。
    let non_loopback = from_peer(
        Request::get("/health").body(Body::empty()).unwrap(),
        IpAddr::from([10, 0, 0, 2]),
    );
    assert_eq!(
        call(&app.http, non_loopback).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    app.manager.shutdown().await.unwrap();
}

fn cloudfront_vpc_cidrs() -> Vec<String> {
    (0..220_u16)
        .map(|i| format!("15.158.{i}.0/24"))
        .chain((0..20_u16).map(|i| format!("2600:9000:{i:x}::/48")))
        .chain(std::iter::once("10.61.0.0/16".to_owned()))
        .collect()
}

fn xff_req(peer: &str, headers: &[&str]) -> Request<Body> {
    let mut builder = Request::get("/");
    for value in headers {
        builder = builder.header("x-forwarded-for", *value);
    }
    from_peer(
        builder.body(Body::empty()).unwrap(),
        peer.parse::<IpAddr>().unwrap(),
    )
}

struct EnvGuard(Vec<(&'static str, Option<std::ffi::OsString>)>);

impl Drop for EnvGuard {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: 本测试通过 cargo nextest 在独立子进程中执行（或 `--test-threads=1`），恢复环境变量时无并发线程读写进程环境。
        unsafe {
            for (key, prev) in self.0.drain(..).rev() {
                match prev {
                    Some(v) => std::env::set_var(key, v),
                    None => std::env::remove_var(key),
                }
            }
        }
    }
}

/// CloudFront 回源段 + VPC 10.61.0.0/16 的 ALB -> kxed 多跳解析、伪造 XFF 边界与限流同源验证。
#[tokio::test]
async fn cloudfront_and_alb_vpc_multi_hop_and_spoofed_xff_boundaries() {
    let mut app = secured(behind(json!(cloudfront_vpc_cidrs()), true), echo(), None).await;
    let alb = "10.61.12.34";
    for (peer, headers, expected) in [
        (alb, &["203.0.113.50, 15.158.199.10"][..], "203.0.113.50"),
        (
            alb,
            &["2001:db8:cafe::42, 2600:9000:1::10"][..],
            "2001:db8:cafe::42",
        ),
        (
            alb,
            &["10.61.9.9, 203.0.113.51, 15.158.199.10"][..],
            "203.0.113.51",
        ),
        (
            alb,
            &["garbage!@#, 203.0.113.52, 15.158.199.10"][..],
            "203.0.113.52",
        ),
        (
            alb,
            &["1.2.3.4, 203.0.113.53", "15.158.199.10"][..],
            "203.0.113.53",
        ),
        (
            "::ffff:10.61.12.34",
            &["::ffff:203.0.113.54, ::ffff:15.158.199.10"][..],
            "203.0.113.54",
        ),
        (alb, &["10.61.2.2, 15.158.199.10"][..], "10.61.2.2"),
    ] {
        let res = call(&app.http, xff_req(peer, headers)).await;
        assert_eq!(res, (StatusCode::OK, expected.into()), "{peer} {headers:?}");
    }
    // 伪造最左公网 IP 与正常请求共享限流桶；中间非法跳 fail-closed 返回 503。
    let spoofed = xff_req(alb, &["1.2.3.4, 203.0.113.50, 15.158.199.10"]);
    assert_eq!(
        call(&app.http, spoofed).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    let broken = xff_req(alb, &["203.0.113.52, not-an-ip, 15.158.199.10"]);
    assert_eq!(
        call(&app.http, broken).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(forwarded_header_ignore_total(&app), 0);

    // 不可信公网对端直连伪造 XFF：严格返回对端 IP 并累加忽略指标。
    let direct = xff_req("198.51.100.77", &["203.0.113.55, 15.158.199.10"]);
    assert_eq!(
        call(&app.http, direct).await,
        (StatusCode::OK, "198.51.100.77".into())
    );
    assert_eq!(forwarded_header_ignore_total(&app), 1);
    app.manager.shutdown().await.unwrap();
}

/// 经 `KXED__SECURITY__TRUSTED_PROXY__CIDRS_FILE` 文件注入 200+ 条 CloudFront+VPC CIDR 并端到端生效。
#[tokio::test]
#[allow(unsafe_code)]
async fn cidrs_file_env_injects_over_two_hundred_cidrs_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let cidrs = cloudfront_vpc_cidrs();
    let cidrs_path = dir.path().join("trusted_cidrs");
    std::fs::write(&cidrs_path, format!("{}\n", cidrs.join(","))).unwrap();

    let repo = {
        let keys = [
            "KXED__SECURITY__TRUSTED_PROXY__CIDRS",
            "KXED__SECURITY__TRUSTED_PROXY__CIDRS_FILE",
        ];
        let _guard = EnvGuard(keys.iter().map(|&k| (k, std::env::var_os(k))).collect());
        // SAFETY: 本测试通过 cargo nextest 在独立子进程中执行（或 `--test-threads=1`），由 EnvGuard 在加载后恢复，无并发线程读写进程环境。
        unsafe {
            std::env::remove_var(keys[0]);
            std::env::set_var(keys[1], cidrs_path.as_os_str());
        }
        ConfigLoader::testing()
            .read_process_environment(true)
            .with_override("security.trusted_proxy.policy", "forwarded_headers")
            .unwrap()
            .with_override("security.trusted_proxy.rate_key_buckets", 65_536)
            .unwrap()
            .load()
            .unwrap()
    };

    let config = repo.config::<SecurityConfig>().unwrap();
    assert_eq!(config.trusted_proxy.cidrs.len(), cidrs.len());
    let mut app = secured(repo, echo(), None).await;
    let req = xff_req("10.61.8.9", &["9.9.9.9, 203.0.113.88, 15.158.219.5"]);
    assert_eq!(
        call(&app.http, req).await,
        (StatusCode::OK, "203.0.113.88".into())
    );
    app.manager.shutdown().await.unwrap();
}
