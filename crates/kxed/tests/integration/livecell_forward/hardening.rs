//! Livecell 路由自带 `livecell.content_security_policy`，SecurityPlugin 的全站 CSP 只补没有 CSP 的响应：
//! 页面拿到 Livecell 的策略、API 路由拿到全站策略。Livecell 策略封死 runtime 或放得过宽都启动失败，
//! body limit 装不下上传合同同样启动失败。

#![cfg(all(feature = "livecell", feature = "security"))]

use super::plugin;
use super::support::config_with;
use kxed::plugins::livecell::REQUIRED_CSP;

const GLOBAL_CSP: &str = "default-src 'none'; frame-ancestors 'none'; base-uri 'none'";
const LARGE_BODY: usize = 64 * 1024 * 1024;

async fn start_with(overrides: &[(&str, serde_json::Value)]) -> Result<kxed::Running, String> {
    kxed::App::new()
        .runtime_config(config_with(overrides))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/api/ping", || async { "pong" });
        })
        .plugin(kxed::plugins::security::SecurityPlugin::new())
        .plugin(plugin())
        .start()
        .await
        .map_err(|error| error.to_string())
}

fn large_body() -> (&'static str, serde_json::Value) {
    ("security.body_limit_bytes", serde_json::json!(LARGE_BODY))
}

async fn csp(running: &kxed::Running, path: &str) -> String {
    let response = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .get(format!("http://{}{path}", running.http_addr()))
        .send()
        .await
        .expect("request");
    response.headers()["content-security-policy"]
        .to_str()
        .unwrap()
        .to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_carries_the_livecell_policy_and_an_api_route_the_global_one() {
    let running = start_with(&[large_body()])
        .await
        .expect("the default policies start once the body limit fits uploads");
    assert_eq!(csp(&running, "/forward").await, REQUIRED_CSP);
    assert_eq!(csp(&running, "/api/ping").await, GLOBAL_CSP);
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_livecell_policy_that_blocks_the_runtime_fails_the_process_closed() {
    let error = start_with(&[
        large_body(),
        (
            "livecell.content_security_policy",
            serde_json::json!(GLOBAL_CSP),
        ),
    ])
    .await
    .err()
    .expect("a page policy that blocks the runtime must not start");
    assert!(
        error.contains("livecell.content_security_policy"),
        "{error}"
    );
    assert!(error.contains("script-src"), "{error}");
    assert!(error.contains(REQUIRED_CSP), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_livecell_policy_that_allows_inline_scripts_fails_the_process_closed() {
    let wide = REQUIRED_CSP.replacen("script-src 'self'", "script-src 'self' 'unsafe-inline'", 1);
    assert_ne!(
        wide, REQUIRED_CSP,
        "the required policy names script-src 'self'"
    );
    let error = start_with(&[
        large_body(),
        ("livecell.content_security_policy", serde_json::json!(wide)),
    ])
    .await
    .err()
    .expect("a page policy that lets injected markup run scripts must not start");
    assert!(error.contains("too permissive"), "{error}");
    assert!(error.contains("'unsafe-inline'"), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_body_limit_below_the_upload_contract_fails_the_process_closed() {
    let error = start_with(&[("security.body_limit_bytes", serde_json::json!(1024 * 1024))])
        .await
        .err()
        .expect("1 MiB body limit cannot serve the 2 MiB upload contract");
    assert!(error.contains("security.body_limit_bytes"), "{error}");
    assert!(error.contains("2097152"), "{error}");
}

/// 没有注册 SecurityPlugin 的 binary 不受 body limit 交叉校验影响，页面照样带 Livecell 自己的策略。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn livecell_alone_starts_and_still_sends_its_policy() {
    let running = kxed::App::new()
        .runtime_config(config_with(&[]))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin())
        .start()
        .await
        .expect("Livecell without SecurityPlugin must start");
    assert_eq!(csp(&running, "/forward").await, REQUIRED_CSP);
    running.shutdown().await.unwrap();
}
