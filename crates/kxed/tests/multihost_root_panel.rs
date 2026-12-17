#![cfg(all(
    feature = "auth",
    feature = "auth-session",
    feature = "session",
    feature = "livecell-fly"
))]
//! 多域名同进程根路径后台端到端集成测试（独立二进制，承载全局 `#[query(public, get = "/{code}")]` 声明）。
//! 验证 `SiteAuthPolicy` 按 Host 隔离、`LivecellPlugin::with_hosts` 主路由回退、登录静态资源匿名放行与未登录/无权限分流。

use kxed::axum::http::header::LOCATION;
use kxed::config::ConfigLoader;
use kxed::plugins::auth::{AuthPlugin, MemoryAuthStore};
use kxed::plugins::livecell::fly::account::{
    AccountError, AccountLogin, AccountPrincipal, AccountProfile, AccountService,
};
use kxed::plugins::livecell::fly::Panel;
use kxed::plugins::livecell::sdui::Brand;
use kxed::plugins::livecell::{
    FlyAccountPlugin, FlyAccounts, LiveComponent, LivecellPlugin, RenderCtx, RenderSsr, Tenancy,
    Viewer,
};
use kxed::plugins::session::SessionPlugin;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed_core::testing::EVENT_LIMIT;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Serialize, Deserialize, Validate, ToSchema)]
struct ShortLinkInput {
    #[garde(skip)]
    code: String,
}

/// 进程内存在的公开单段路由 `GET /{code}`：不得把 `SiteAuthPolicy::Required` 的后台单段路径（如 `/funnels`）判成匿名。
#[query(public, get = "/{code}")]
async fn public_short_link(_ctx: &AppCtx, input: ShortLinkInput) -> Result<String, AppErr> {
    Ok(format!("proc:{}", input.code))
}

struct PanelStub(&'static str);

impl LiveComponent for PanelStub {
    fn title(&self) -> Option<String> {
        Some(self.0.to_owned())
    }

    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        self.0
    }
}

struct TestAccounts;

impl AccountService for TestAccounts {
    async fn login(
        &self,
        username: &str,
        password: &str,
        _: Option<IpAddr>,
    ) -> Result<AccountLogin, AccountError> {
        if username == "alice" && password == "secret" {
            Ok(AccountLogin::Authenticated(AccountPrincipal {
                subject: "1".to_owned(),
                security_stamp: "s1".to_owned(),
            }))
        } else {
            Err(AccountError::InvalidCredentials)
        }
    }

    async fn is_session_valid(&self, _: &Viewer, stamp: &str) -> Result<bool, AccountError> {
        Ok(stamp == "s1")
    }

    async fn allows(&self, _: &str, viewer: &Viewer, path: &str) -> Result<bool, AccountError> {
        Ok(viewer.subject() == Some("1") && path != "/secret")
    }

    async fn profile(&self, _: &Viewer) -> Result<AccountProfile, AccountError> {
        Ok(AccountProfile::with_identifier("alice", "Alice", false))
    }

    async fn update_profile(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
        Ok(())
    }
}

fn test_config(overrides: &[(&str, Value)]) -> ConfigLoader {
    let mut loader = ConfigLoader::testing();
    let base = [
        ("fabric.cluster.bind", json!("127.0.0.1:0")),
        ("fabric.gossip.bind", json!("127.0.0.1:0")),
        ("server.http.bind", json!("127.0.0.1:0")),
        ("tasks.storage.url", json!("sqlite::memory:")),
    ];
    for (key, value) in base.iter().chain(overrides) {
        loader = loader.with_override(key, value.clone()).expect("override");
    }
    loader
}

async fn send_http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (u16, Vec<(String, String)>, String) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let mut request = format!("{method} {path} HTTP/1.1\r\n");
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    if !body.is_empty() {
        request.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    request.push_str("Connection: close\r\n\r\n");
    request.push_str(body);
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut bytes = Vec::new();
    let _ = tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut bytes)).await;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let (head, payload) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("invalid HTTP response: {text:?}"));
    let parsed_headers = lines
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        })
        .collect();
    (status, parsed_headers, payload.to_owned())
}

fn first_header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

fn extract_cookie_pair(headers: &[(String, String)]) -> Option<String> {
    headers
        .iter()
        .filter(|(k, _)| k == "set-cookie")
        .filter_map(|(_, v)| v.split(';').next())
        .map(str::trim)
        .find(|pair| !pair.is_empty())
        .map(ToOwned::to_owned)
}

fn extract_csrf(html: &str) -> String {
    html.split("<input")
        .filter_map(|part| part.split_once('>'))
        .map(|(tag, _)| tag)
        .find(|tag| tag.contains(r#"name="csrf""#))
        .expect("csrf hidden input")
        .split_once(r#"value=""#)
        .expect("csrf value")
        .1
        .split('"')
        .next()
        .unwrap()
        .to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn multihost_root_panel_isolates_auth_allows_login_assets_and_falls_back_to_main_routes() {
    let accounts = Arc::new(FlyAccounts::new("/account", "/", TestAccounts).expect("accounts"));
    let livecell = LivecellPlugin::new().with_hosts(["admin.test", "127.0.0.1", "localhost"]);
    let runtime = livecell.runtime();

    let running = App::new()
        .config(test_config(&[
            ("audit.actor_id_type", json!("varchar")),
            ("auth.default_policy", json!("required")),
            ("i18n.supported", json!(["en", "zh-CN"])),
        ]))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(64).unwrap(), accounts.clone())
                .with_sessions(),
        )
        .plugin(
            FlyAccountPlugin::new(accounts.clone())
                .with_tenancy(Tenancy::Single)
                .with_panels_ctx(move |accounts, _| {
                    Panel::new("root", "/", accounts)
                        .brand(Brand::make("Root Admin").url("/"))
                        .page("", "Overview", || PanelStub("root-home"))
                        .page("funnels", "Funnels", || PanelStub("funnels-page"))
                        .page("secret", "Secret", || PanelStub("secret-page"))
                        .register(&runtime)?;
                    Ok(())
                }),
        )
        .plugin(livecell)
        .routes(|router| {
            router
                .with_site_policy(SitePolicy::new().with_auth(SiteAuthPolicy::Required))
                .get("/admin", || async {
                    (StatusCode::MOVED_PERMANENTLY, [(LOCATION, "/")])
                })
                .get("/admin/funnels", || async {
                    (StatusCode::MOVED_PERMANENTLY, [(LOCATION, "/funnels")])
                })
                .get("/api/ping", || async { "pong" })
                .group("/docs", |docs| {
                    docs.with_site_policy(SitePolicy::new().with_auth(SiteAuthPolicy::Anonymous))
                        .get("", || async { "admin-docs" });
                })
                .hosts(&["glink.test", "short.test"], |public| {
                    public
                        .with_site_policy(
                            SitePolicy::new()
                                .with_stateless_session()
                                .with_auth(SiteAuthPolicy::Passthrough),
                        )
                        .get("/", || async { "short-home" })
                        .get("/{code}", |Path(code): Path<String>| async move {
                            format!("short:{code}")
                        });
                })
                .host_pattern("{slug}.edge.test", |edge| {
                    edge.with_site_policy(
                        SitePolicy::new()
                            .with_stateless_session()
                            .with_auth(SiteAuthPolicy::Passthrough),
                    )
                    .post(
                        "/{*key}",
                        |params: HostCaptures,
                         Path(key): Path<String>,
                         headers: kxed::axum::http::HeaderMap| async move {
                            let slug = params.get("slug").unwrap_or("-");
                            let auth = headers
                                .get("authorization")
                                .and_then(|v| v.to_str().ok())
                                .unwrap_or("none");
                            format!("{slug}:{key}:{auth}")
                        },
                    );
                });
        })
        .start()
        .await
        .expect("start multihost app");
    let addr = running.http_addr();

    // 1) 公开短链域与边缘上传域：匿名透传、原样保留自定义 Authorization 头、零 Set-Cookie、无法触达 Livecell。
    let (status, headers, body) =
        send_http(addr, "GET", "/promo1", &[("Host", "glink.test")], "").await;
    assert_eq!((status, body.as_str()), (200, "short:promo1"));
    assert!(first_header(&headers, "set-cookie").is_none());

    let (status, headers, body) = send_http(
        addr,
        "POST",
        "/files/report.pdf",
        &[
            ("Host", "acme.edge.test"),
            ("Authorization", "Bearer tus-custom-token"),
        ],
        "",
    )
    .await;
    assert_eq!(
        (status, body.as_str()),
        (200, "acme:files/report.pdf:Bearer tus-custom-token")
    );
    assert!(first_header(&headers, "set-cookie").is_none());

    let (status, _, _) = send_http(
        addr,
        "GET",
        "/_livecell/runtime.js",
        &[("Host", "glink.test")],
        "",
    )
    .await;
    assert_eq!(status, 404);
    let (status, _, body) =
        send_http(addr, "GET", "/_livecell", &[("Host", "glink.test")], "").await;
    assert_eq!(
        (status, body.as_str()),
        (200, "short:_livecell"),
        "public host /{{code}} owns /_livecell and never hits Livecell WS/capability"
    );

    // 2) 后台多域名（admin.test / 127.0.0.1 / localhost）：即使二进制存在 public `GET /{code}`，
    // 未登录访问 `/` 与单段 `/funnels` 依然被拦截（HTML 跳登录，JSON 返回 401）。
    for host in ["admin.test", "127.0.0.1", "localhost"] {
        for (path, expected_loc) in [
            ("/", "/account/login?return_to=%2F"),
            ("/funnels", "/account/login?return_to=%2Ffunnels"),
        ] {
            let (status, headers, _) = send_http(
                addr,
                "GET",
                path,
                &[("Host", host), ("Accept", "text/html")],
                "",
            )
            .await;
            assert_eq!(status, 302, "host={host} path={path}");
            assert_eq!(
                first_header(&headers, "location"),
                Some(expected_loc),
                "host={host} path={path}"
            );
        }
        let (status, _, _) = send_http(
            addr,
            "GET",
            "/funnels",
            &[("Host", host), ("Accept", "application/json")],
            "",
        )
        .await;
        assert_eq!(status, 401, "host={host}");
    }

    // 3) 登录页静态资源、语言切换、GET /_livecell、GET /_livecell/stream 探针与后台内显式匿名子组 `/docs` 均匿名可达；POST 命令/热重绑/上传端点仍要求认证。
    for path in [
        "/account/login",
        "/_livecell",
        "/_livecell/style.css",
        "/_livecell/runtime.js",
        "/_livecell/favicon.svg",
        "/docs",
    ] {
        let (status, _, _) = send_http(addr, "GET", path, &[("Host", "admin.test")], "").await;
        assert_eq!(status, 200, "anonymous GET {path} must succeed");
    }
    let (status, _, _) = send_http(
        addr,
        "GET",
        "/_livecell/stream",
        &[
            ("Host", "admin.test"),
            ("Accept", "text/event-stream"),
            ("X-Livecell-Probe", "1"),
        ],
        "",
    )
    .await;
    assert_eq!(
        status, 200,
        "anonymous GET /_livecell/stream probe must succeed"
    );
    let (status, _, _) = send_http(
        addr,
        "POST",
        "/_livecell/locale",
        &[("Host", "admin.test"), ("Content-Type", "application/json")],
        r#"{"locale":"zh-CN"}"#,
    )
    .await;
    assert_eq!(status, 200);
    for (method, path) in [
        ("POST", "/_livecell"),
        ("POST", "/_livecell/stream/rebind"),
        ("POST", "/_livecell/upload"),
    ] {
        let (status, _, _) = send_http(addr, method, path, &[("Host", "admin.test")], "").await;
        assert_eq!(status, 401, "{method} {path} must require auth");
    }

    // 4) 登录后访问多后台域、主路由回退（/admin/funnels 301、/api/ping 200、GET /_livecell 能力端点）与已登录无权限 403。
    let (status, login_headers, login_html) =
        send_http(addr, "GET", "/account/login", &[("Host", "admin.test")], "").await;
    assert_eq!(status, 200);
    let init_cookie = extract_cookie_pair(&login_headers).expect("initial session cookie");
    let csrf = extract_csrf(&login_html);
    let form = format!("csrf={csrf}&username=alice&password=secret");
    let (status, post_headers, _) = send_http(
        addr,
        "POST",
        "/account/login",
        &[
            ("Host", "admin.test"),
            ("Cookie", &init_cookie),
            ("Content-Type", "application/x-www-form-urlencoded"),
        ],
        &form,
    )
    .await;
    assert_eq!(status, 303);
    let auth_cookie = extract_cookie_pair(&post_headers).unwrap_or(init_cookie);

    for host in ["admin.test", "127.0.0.1", "localhost"] {
        let (status, _, body) = send_http(
            addr,
            "GET",
            "/",
            &[
                ("Host", host),
                ("Accept", "text/html"),
                ("Cookie", &auth_cookie),
            ],
            "",
        )
        .await;
        assert_eq!(status, 200, "host={host}: {body}");
        assert!(body.contains("root-home"), "host={host}: {body}");

        let (status, headers, _) = send_http(
            addr,
            "GET",
            "/admin/funnels",
            &[("Host", host), ("Cookie", &auth_cookie)],
            "",
        )
        .await;
        assert_eq!(status, 301, "host={host}");
        assert_eq!(first_header(&headers, "location"), Some("/funnels"));

        let (status, _, body) = send_http(
            addr,
            "GET",
            "/api/ping",
            &[("Host", host), ("Cookie", &auth_cookie)],
            "",
        )
        .await;
        assert_eq!((status, body.as_str()), (200, "pong"), "host={host}");

        let (status, _, body) = send_http(
            addr,
            "GET",
            "/_livecell",
            &[("Host", host), ("Cookie", &auth_cookie)],
            "",
        )
        .await;
        assert_eq!(
            status, 200,
            "GET /_livecell capability/WS route must not be shadowed with 405 on host={host}: {body}"
        );
    }

    // 已登录但无权限访问 /secret：必须返回 403，不重定向到登录页。
    let (status, headers, _) = send_http(
        addr,
        "GET",
        "/secret",
        &[
            ("Host", "admin.test"),
            ("Accept", "text/html"),
            ("Cookie", &auth_cookie),
        ],
        "",
    )
    .await;
    assert_eq!(status, 403);
    assert!(first_header(&headers, "location").is_none());

    running.shutdown().await.expect("shutdown");
}
