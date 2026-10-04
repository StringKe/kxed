//! Livecell 与官方 HTTP 加固策略的启动期交叉校验：CSP 与 body limit 冲突时
//! 必须 fail-closed，而不是让页面在浏览器里静默不工作。

#![cfg(all(feature = "livecell", feature = "security"))]

use super::plugin;
use super::support::config_with;

/// style 属性里的动态 CSS 变量与 Trix 注入的样式都受 style-src 约束：少了 'unsafe-inline'
/// 页面在浏览器里静默错位，因此它与 script-src 缺失同属 fail-closed 条件。
const STRICT_STYLE_CSP: &str =
    "default-src 'self'; script-src 'self'; style-src 'self'; connect-src 'self'; base-uri 'none'";

async fn start_with(overrides: &[(&str, serde_json::Value)]) -> Result<kxed::Running, String> {
    kxed::App::new()
        .runtime_config(config_with(overrides))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(kxed::plugins::security::SecurityPlugin::new())
        .plugin(plugin())
        .start()
        .await
        .map_err(|error| error.to_string())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_locked_down_content_security_policy_fails_the_process_closed() {
    let error = start_with(&[
        (
            "security.headers.content_security_policy",
            serde_json::json!("default-src 'none'; frame-ancestors 'none'; base-uri 'none'"),
        ),
        (
            "security.body_limit_bytes",
            serde_json::json!(64 * 1024 * 1024),
        ),
    ])
    .await
    .err()
    .expect("a CSP that blocks the runtime must not start");
    assert!(error.contains("content_security_policy"), "{error}");
    assert!(error.contains("script-src"), "{error}");
    assert!(
        error.contains(kxed::plugins::livecell::REQUIRED_CSP),
        "{error}"
    );
    assert!(error.contains("/_livecell"), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_body_limit_below_the_upload_contract_fails_the_process_closed() {
    let error = start_with(&[
        (
            "security.headers.content_security_policy",
            serde_json::json!(kxed::plugins::livecell::REQUIRED_CSP),
        ),
        ("security.body_limit_bytes", serde_json::json!(1024 * 1024)),
    ])
    .await
    .err()
    .expect("1 MiB body limit cannot serve the 2 MiB upload contract");
    assert!(error.contains("security.body_limit_bytes"), "{error}");
    assert!(error.contains("2097152"), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_policy_that_admits_the_runtime_and_the_upload_size_starts() {
    let running = start_with(&[
        (
            "security.headers.content_security_policy",
            serde_json::json!(kxed::plugins::livecell::REQUIRED_CSP),
        ),
        (
            "security.body_limit_bytes",
            serde_json::json!(64 * 1024 * 1024),
        ),
    ])
    .await
    .expect("a compatible policy must start");
    running.shutdown().await.unwrap();
}

/// 评估里的主场景：两个 plugin 都用默认值，运维没有写过任何 `security` 段。
/// 默认 1 MiB body limit 装不下 2 MiB 上传合同、默认 CSP `default-src 'none'`
/// 封死 runtime，进程必须启动失败而不是让页面在浏览器里静默不工作。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_default_security_and_livecell_combination_fails_the_process_closed() {
    let error = start_with(&[])
        .await
        .err()
        .expect("the default SecurityPlugin policy cannot serve Livecell");
    assert!(error.contains("security.body_limit_bytes"), "{error}");
    assert!(error.contains("2097152"), "{error}");

    // 只放开 body limit 之后仍然撞上默认 CSP：两条默认值各自独立不兼容。
    let error = start_with(&[(
        "security.body_limit_bytes",
        serde_json::json!(64 * 1024 * 1024),
    )])
    .await
    .err()
    .expect("the default CSP still blocks the runtime");
    assert!(error.contains("content_security_policy"), "{error}");
    assert!(error.contains("script-src"), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_style_src_without_unsafe_inline_fails_the_process_closed() {
    let error = start_with(&[
        (
            "security.headers.content_security_policy",
            serde_json::json!(STRICT_STYLE_CSP),
        ),
        (
            "security.body_limit_bytes",
            serde_json::json!(64 * 1024 * 1024),
        ),
    ])
    .await
    .err()
    .expect("a CSP without style-src 'unsafe-inline' must not start");
    assert!(error.contains("style-src ('unsafe-inline')"), "{error}");
    assert!(
        error.contains(kxed::plugins::livecell::REQUIRED_CSP),
        "{error}"
    );
    assert!(error.contains("/_livecell"), "{error}");
}

/// 没有注册 SecurityPlugin 的 binary 不受这条交叉校验影响：本进程根本没有
/// 加固策略，按一条不存在的 CSP 冲突失败是错的。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn livecell_alone_starts_without_a_security_policy() {
    let running = kxed::App::new()
        .runtime_config(config_with(&[]))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin())
        .start()
        .await
        .expect("Livecell without SecurityPlugin must start");
    running.shutdown().await.unwrap();
}
