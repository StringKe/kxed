//! Host 作用域 `AnonymousPaths` 隔离、`/{locale}` 前缀剥离与 `SiteAuthPolicy::Required` 传输放行回归测试。

use super::path_policy::{PathAuthMode, PathPolicy};
use crate::auth::layer::AnonymousRule;
use crate::auth::{AnonymousPaths, AuthConfig};
use kxed_core::ConfigSection;
use kxed_core::http::Method;
use kxed_runtime::procedure::ProcedureTransportEndpoint;
use kxed_web_site::SiteAuthPolicy;
use std::collections::BTreeMap;

fn required_config() -> AuthConfig {
    let mut value = AuthConfig::defaults();
    value["default_policy"] = serde_json::json!("required");
    value["anonymous_paths"] = serde_json::json!(["/public"]);
    serde_json::from_value(value).unwrap()
}

#[test]
fn host_scoped_rules_isolate_sites_and_distinguish_anonymous_from_passthrough() {
    let paths = AnonymousPaths::default();
    paths.for_host("Site-A.Test").register("/public-a").unwrap();
    paths
        .for_host("site-a.test")
        .register_exact("/login")
        .unwrap();
    paths
        .for_host("site-a.test")
        .register_passthrough("/webhook")
        .unwrap();
    paths
        .for_host("site-a.test")
        .register_passthrough_method_exact(Method::POST, "/mcp-a")
        .unwrap();
    assert!(paths.for_host("https://bad.test").register("/x").is_err());

    let config = required_config();
    let registered = paths.seal(&config, BTreeMap::new()).unwrap();
    let policy = PathPolicy::compile(
        &config,
        &registered.rules(),
        vec![
            ProcedureTransportEndpoint::exact_post("/mcp"),
            ProcedureTransportEndpoint::exact_post("/jsonrpc"),
            ProcedureTransportEndpoint::prefix_post("/acme.rpc.Service"),
        ],
    );

    // Site A 命中自身的 Host 作用域规则（含 SiteAuthPolicy::Required）。
    assert_eq!(
        policy.mode_for_site_request_with_context(
            SiteAuthPolicy::Required,
            Some("site-a.test"),
            None,
            &Method::GET,
            "/public-a/item",
            "/public-a/item",
        ),
        PathAuthMode::Anonymous
    );
    assert_eq!(
        policy.mode_for_site_request_with_context(
            SiteAuthPolicy::Required,
            Some("site-a.test"),
            None,
            &Method::GET,
            "/login",
            "/login",
        ),
        PathAuthMode::Anonymous
    );
    assert_eq!(
        policy.mode_for_site_request_with_context(
            SiteAuthPolicy::Required,
            Some("site-a.test"),
            None,
            &Method::POST,
            "/webhook/stripe",
            "/webhook/stripe",
        ),
        PathAuthMode::Passthrough
    );
    assert_eq!(
        policy.mode_for_site_request_with_context(
            SiteAuthPolicy::Required,
            Some("site-a.test"),
            None,
            &Method::POST,
            "/mcp-a",
            "/mcp-a",
        ),
        PathAuthMode::Passthrough
    );
    assert_eq!(
        policy.mode_for_site_request_with_context(
            SiteAuthPolicy::Required,
            Some("site-a.test"),
            None,
            &Method::GET,
            "/mcp-a",
            "/mcp-a",
        ),
        PathAuthMode::Required
    );

    // Site B（SiteAuthPolicy::Required）绝不被 Site A 的规则洞穿，无 Host 同样 fail-closed。
    for host in [Some("site-b.test"), None] {
        for (method, path) in [
            (Method::GET, "/public-a/item"),
            (Method::GET, "/login"),
            (Method::POST, "/webhook/stripe"),
            (Method::POST, "/mcp-a"),
        ] {
            assert_eq!(
                policy.mode_for_site_request_with_context(
                    SiteAuthPolicy::Required,
                    host,
                    None,
                    &method,
                    path,
                    path,
                ),
                PathAuthMode::Required,
                "host={host:?} {method} {path}"
            );
        }
    }

    // SiteAuthPolicy::Required 放行 /mcp、/jsonrpc 与 gRPC 公开传输端点，拒绝非 POST 与编码伪装。
    for path in ["/mcp", "/jsonrpc", "/acme.rpc.Service/Ping"] {
        assert_eq!(
            policy.mode_for_site_request_with_context(
                SiteAuthPolicy::Required,
                Some("site-b.test"),
                None,
                &Method::POST,
                path,
                path,
            ),
            PathAuthMode::Anonymous,
            "{path}"
        );
        assert_eq!(
            policy.mode_for_site_request_with_context(
                SiteAuthPolicy::Required,
                Some("site-b.test"),
                None,
                &Method::GET,
                path,
                path,
            ),
            PathAuthMode::Required,
            "GET {path}"
        );
    }

    // 同 Host 下同时登记匿名与透传冲突在 seal 阶段失败。
    let conflict = AnonymousPaths::default();
    conflict.for_host("site-a.test").register("/dup").unwrap();
    conflict
        .for_host("site-a.test")
        .register_passthrough("/dup")
        .unwrap();
    assert!(conflict.seal(&config, BTreeMap::new()).is_err());
}

#[test]
fn locale_prefix_stripping_matches_rules_and_blocks_percent_disguise() {
    let mut value = AuthConfig::defaults();
    value["default_policy"] = serde_json::json!("anonymous");
    value["required_paths"] = serde_json::json!(["/admin"]);
    let config: AuthConfig = serde_json::from_value(value).unwrap();
    let policy = PathPolicy::compile(
        &config,
        &[
            AnonymousRule::Exact("/account/login"),
            AnonymousRule::HostExact {
                host: "shop.test",
                path: "/catalog",
            },
            AnonymousRule::PassthroughExact("/oauth/token"),
        ],
        Vec::new(),
    );

    let locales = vec!["en".to_owned(), "zh-CN".to_owned(), "ar".to_owned()];

    // 带 /{locale} 前缀命中精确匿名/透传与 Host 规则。
    assert_eq!(
        policy.mode_for_site_request_with_context(
            SiteAuthPolicy::Required,
            Some("shop.test"),
            Some(&locales),
            &Method::GET,
            "/zh-CN/account/login",
            "/zh-CN/account/login",
        ),
        PathAuthMode::Anonymous
    );
    assert_eq!(
        policy.mode_for_site_request_with_context(
            SiteAuthPolicy::Required,
            Some("shop.test"),
            Some(&locales),
            &Method::GET,
            "/ar/catalog",
            "/ar/catalog",
        ),
        PathAuthMode::Anonymous
    );
    assert_eq!(
        policy.mode_for_site_request_with_context(
            SiteAuthPolicy::Required,
            Some("shop.test"),
            Some(&locales),
            &Method::POST,
            "/en/oauth/token",
            "/en/oauth/token",
        ),
        PathAuthMode::Passthrough
    );
    // 非受支持语言前缀不剥离。
    assert_eq!(
        policy.mode_for_site_request_with_context(
            SiteAuthPolicy::Required,
            Some("shop.test"),
            Some(&locales),
            &Method::GET,
            "/fr/account/login",
            "/fr/account/login",
        ),
        PathAuthMode::Required
    );
    // 百分号编码伪装语言前缀或内层路径均不得绕过。
    for raw in ["/%7ah-CN/account/login", "/zh-CN/%61ccount/login"] {
        assert_eq!(
            policy.mode_for_site_request_with_context(
                SiteAuthPolicy::Required,
                Some("shop.test"),
                Some(&locales),
                &Method::GET,
                raw,
                "/zh-CN/account/login",
            ),
            PathAuthMode::Required,
            "{raw}"
        );
    }
    // 剥离 /{locale} 后仍严格命中 required_paths，防止 /zh-CN/admin 绕过 /admin 保护。
    assert_eq!(
        policy.mode_for_site_request_with_context(
            SiteAuthPolicy::Default,
            Some("shop.test"),
            Some(&locales),
            &Method::GET,
            "/zh-CN/admin/users",
            "/zh-CN/admin/users",
        ),
        PathAuthMode::Required
    );
}
