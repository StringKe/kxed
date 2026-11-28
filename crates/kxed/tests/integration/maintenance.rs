//! 维护模式经真实端口：`down` 与 `up` 命令写共享 Task 存储，另一个 App 实例据此回 503；
//! 运维端点、已建立的 WebSocket 连接与带放行 cookie 的浏览器不受影响。

use kxed::app::AppCtxAccess as _;
use kxed::maintenance::Maintenance;
use kxed::net::{Ws, WsFrame};
use kxed::prelude::*;
use kxed::task::TaskService;
use kxed::testing::{TestApp, EVENT_LIMIT};
use kxed_core::ConfigLoader;
use std::path::Path;
use std::time::Duration;

const SECRET: &str = "let-me-in-0123456789-0123456789-0";

fn app(config: ConfigLoader) -> App {
    App::new()
        .config(config)
        .routes(|router| {
            router.get("/hello", || async { "hello" });
        })
        .ws("/echo", |mut socket: Ws| async move {
            while let Some(frame) = socket.recv().await? {
                if let WsFrame::Text(text) = frame {
                    socket.send_text(text)?;
                }
            }
            Ok(())
        })
}

/// 命令进程与服务进程共用的文件 SQLite Task 存储。
fn shared(directory: &Path) -> ConfigLoader {
    let tasks = directory.join("tasks.sqlite");
    kxed::testing::config()
        .with_override(
            "tasks.storage.url",
            format!("sqlite://{}?mode=rwc", tasks.display()),
        )
        .unwrap()
}

async fn call(config: ConfigLoader, argv: &[&str]) -> kxed::testing::CommandOutcome {
    App::new()
        .without_logging()
        .config(config)
        .call(argv.iter().copied())
        .await
}

/// 服务进程每个 `tasks.storage.poll_interval` 读一次控制行，写入之后在 `EVENT_LIMIT` 内跟上。
async fn until_status(running: &TestApp, path: &str, expected: u16) {
    let settled = tokio::time::timeout(EVENT_LIMIT, async {
        while running.get(path).await.status() != expected {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    settled
        .await
        .unwrap_or_else(|_| panic!("{path} did not answer {expected} within EVENT_LIMIT"));
}

async fn assert_operations_answer(running: &TestApp) {
    for path in ["/healthz", "/readyz", "/metrics"] {
        assert_eq!(running.get(path).await.status(), 200, "{path}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn down_and_up_switch_another_app_sharing_the_task_storage() {
    let directory = tempfile::tempdir().unwrap();
    let config = || shared(directory.path());
    let unconfirmed = call(config(), &["down"]).await;
    assert_eq!(unconfirmed.code, 64, "{}", unconfirmed.stderr);
    let both = call(config(), &["down", "--force", "--secret", "--secret-stdin"]).await;
    assert_eq!(both.code, 64, "{}", both.stderr);
    let in_argv = call(config(), &["down", "--force", "--secret", SECRET]).await;
    assert_eq!(in_argv.code, 64, "{}", in_argv.stderr);
    let argv = [
        "down",
        "--force",
        "--retry",
        "30",
        "--secret",
        "--message",
        "Back at noon",
        "--json",
    ];
    let down = call(config(), &argv).await;
    assert_eq!(down.code, 0, "{}\n{}", down.stdout, down.stderr);
    let shown: serde_json::Value = serde_json::from_str(&down.stdout).unwrap();
    assert_eq!(shown["maintenance"], true, "{shown}");
    let bypass = shown["bypass"].as_str().unwrap().to_owned();
    let generated = bypass.strip_prefix("/_kxed/maintenance/").unwrap();
    assert_eq!(generated.len(), 64, "{shown}");

    let running = TestApp::start(app(config())).await.unwrap();
    let browser = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let granted = browser.get(running.url(&bypass)).send().await.unwrap();
    assert_eq!(granted.status(), 302);
    running
        .get("/hello")
        .await
        .assert_status(503)
        .assert_header("retry-after", "30")
        .assert_json(serde_json::json!({ "error": "maintenance", "message": "Back at noon" }));
    let upgrade = running.ws("/echo").await.err().unwrap();
    assert_eq!(
        upgrade.status().map(|status| status.as_u16()),
        Some(503),
        "{upgrade}"
    );
    assert_operations_answer(&running).await;
    running.shutdown().await.unwrap();

    let up = call(config(), &["up"]).await;
    assert_eq!(up.code, 0, "{}\n{}", up.stdout, up.stderr);
    let running = TestApp::start(app(config())).await.unwrap();
    let served = running.get("/hello").await;
    served.assert_status(200);
    assert_eq!(served.text(), "hello");
    running.shutdown().await.unwrap();
}

fn with_secret() -> Maintenance {
    Maintenance::new().with_bypass_secret(SECRET).unwrap()
}

/// 放行 cookie 缺省带 `Secure`；`app.url` 写明 `http://` 时不带，本地 http 开发的浏览器才收得下。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_bypass_cookie_is_secure_unless_the_app_url_is_plain_http() {
    for (url, secure) in [(None, true), (Some("http://localhost:8080"), false)] {
        let mut config = kxed::testing::config();
        if let Some(url) = url {
            config = config.with_override("app.url", url).unwrap();
        }
        let running = TestApp::start(app(config)).await.unwrap();
        let service = running.state::<TaskService>().unwrap();
        service.set_maintenance(Some(with_secret())).await.unwrap();
        until_status(&running, "/hello", 503).await;
        let browser = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let granted = browser
            .get(running.url(&format!("/_kxed/maintenance/{SECRET}")))
            .send();
        let granted = granted.await.unwrap();
        let set_cookie = granted.headers()["set-cookie"].to_str().unwrap();
        assert_eq!(
            set_cookie.ends_with("; Secure"),
            secure,
            "{url:?}: {set_cookie}"
        );
        service.set_maintenance(None).await.unwrap();
        running.shutdown().await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_running_app_follows_the_state_and_keeps_established_sockets() {
    let running = TestApp::start(app(kxed::testing::config())).await.unwrap();
    let mut established = running.ws("/echo").await.unwrap();
    let service = running.state::<TaskService>().unwrap();
    service.set_maintenance(Some(with_secret())).await.unwrap();
    until_status(&running, "/hello", 503).await;
    running
        .get("/hello")
        .await
        .assert_header("retry-after", "60");
    assert_operations_answer(&running).await;
    established.send_text("still here").await.unwrap();
    assert_eq!(established.recv_text().await.unwrap(), "still here");

    let browser = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let wrong = browser
        .get(running.url("/_kxed/maintenance/not-the-secret-0123"))
        .send();
    assert_eq!(wrong.await.unwrap().status(), 503);
    let granted = running.get(&format!("/_kxed/maintenance/{SECRET}")).await;
    granted.assert_status(302).assert_redirect("/");
    let set_cookie = granted.headers()["set-cookie"].to_str().unwrap();
    let cookie = set_cookie.split(';').next().unwrap().to_owned();
    let admitted = browser
        .get(running.url("/hello"))
        .header("cookie", &cookie)
        .send();
    let admitted = admitted.await.unwrap();
    assert_eq!(admitted.status(), 200);
    assert_eq!(admitted.text().await.unwrap(), "hello");
    let forged = format!("kxed_maintenance={}", "0".repeat(64));
    let forged = browser
        .get(running.url("/hello"))
        .header("cookie", forged)
        .send();
    assert_eq!(forged.await.unwrap().status(), 503);

    service.set_maintenance(None).await.unwrap();
    until_status(&running, "/hello", 200).await;
    established.close().await.unwrap();
    running.shutdown().await.unwrap();
}

/// 维护放行一个来源在一分钟内允许的错误口令次数。
#[cfg(feature = "security")]
const SOURCE_FAILURES: usize = 10;

/// 经 SecurityPlugin 的可信代理规则还原来源：同一个代理后面，错满额的客户端回 429，另一个客户端的正确口令照常签发 cookie。
#[cfg(feature = "security")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn behind_a_trusted_proxy_each_forwarded_client_has_its_own_bypass_budget() {
    let config = kxed::testing::config()
        .with_override("security.trusted_proxy.policy", "forwarded_headers")
        .unwrap()
        .with_override("security.trusted_proxy.cidrs", ["127.0.0.0/8"])
        .unwrap();
    let proxied = app(config).plugin(kxed::plugins::security::SecurityPlugin::new());
    let running = TestApp::start(proxied).await.unwrap();
    let service = running.state::<TaskService>().unwrap();
    service.set_maintenance(Some(with_secret())).await.unwrap();
    until_status(&running, "/hello", 503).await;
    let browser = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let open = |path: &str, client: &str| {
        let request = browser.get(running.url(path));
        request.header("x-forwarded-for", client).send()
    };
    let wrong = "/_kxed/maintenance/not-the-secret-0123";
    let right = format!("/_kxed/maintenance/{SECRET}");
    for _ in 0..SOURCE_FAILURES {
        let refused = open(wrong, "203.0.113.7").await.unwrap();
        assert_eq!(refused.status(), 503);
    }
    let throttled = open(&right, "203.0.113.7").await.unwrap();
    assert_eq!(throttled.status(), 429);
    assert!(throttled.headers().contains_key("retry-after"));
    let granted = open(&right, "198.51.100.4").await.unwrap();
    assert_eq!(granted.status(), 302);
    assert!(granted.headers().contains_key("set-cookie"));
    service.set_maintenance(None).await.unwrap();
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_separate_websocket_listener_refuses_upgrades_during_maintenance() {
    let separate = app(kxed::testing::config()).ws_bind("127.0.0.1:0".parse().unwrap());
    let running = TestApp::start(separate).await.unwrap();
    let service = running.state::<TaskService>().unwrap();
    service
        .set_maintenance(Some(Maintenance::new()))
        .await
        .unwrap();
    until_status(&running, "/hello", 503).await;
    let upgrade = running.ws("/echo").await.err().unwrap();
    assert_eq!(
        upgrade.status().map(|status| status.as_u16()),
        Some(503),
        "{upgrade}"
    );
    service.set_maintenance(None).await.unwrap();
    until_status(&running, "/hello", 200).await;
    let mut socket = running.ws("/echo").await.unwrap();
    socket.send_text("back").await.unwrap();
    assert_eq!(socket.recv_text().await.unwrap(), "back");
    socket.close().await.unwrap();
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_maintenance_page_renders_the_message_with_503() {
    let page = |message: Option<&str>| {
        kxed::axum::response::Html(format!("<p>{}</p>", message.unwrap_or("Down")))
    };
    let running = TestApp::start(app(kxed::testing::config()).maintenance_page(page))
        .await
        .unwrap();
    let service = running.state::<TaskService>().unwrap();
    let maintenance = Maintenance::new()
        .with_retry_after(90)
        .with_message("Upgrading");
    service.set_maintenance(Some(maintenance)).await.unwrap();
    until_status(&running, "/hello", 503).await;
    let page = running.get("/hello").await;
    page.assert_header("retry-after", "90");
    let content_type = page.headers()["content-type"].to_str().unwrap().to_owned();
    assert!(content_type.starts_with("text/html"), "{content_type}");
    assert_eq!(page.text(), "<p>Upgrading</p>");
    service.set_maintenance(None).await.unwrap();
    running.shutdown().await.unwrap();
}
