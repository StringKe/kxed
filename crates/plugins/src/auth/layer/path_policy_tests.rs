use super::path_policy::{PathAuthMode, PathPolicy};
use crate::auth::layer::AnonymousRule;
use crate::auth::layer::anonymous::Registered;
use crate::auth::{AuthConfig, AuthGuards};
use kxed_core::http::Method;
use kxed_core::{ConfigSection, GuardName};
use kxed_runtime::procedure::ProcedureTransportEndpoint;
use kxed_web_site::SiteAuthPolicy;
use std::collections::{BTreeMap, BTreeSet};

fn test_config() -> AuthConfig {
    let mut value = AuthConfig::defaults();
    value["default_policy"] = serde_json::json!("required");
    value["anonymous_paths"] = serde_json::json!(["/public"]);
    serde_json::from_value(value).unwrap()
}

#[test]
fn pure_path_api_covers_get_only_while_request_api_covers_post_only_transports() {
    let config = test_config();
    let default_guard = GuardName::new("user").unwrap();
    let guards = AuthGuards::new(
        default_guard.clone(),
        BTreeSet::from([default_guard]),
        BTreeMap::new(),
        &config,
        &Registered::default(),
        vec![
            ProcedureTransportEndpoint::exact_post("/jsonrpc"),
            ProcedureTransportEndpoint::exact_post("/mcp"),
        ],
    );

    assert_eq!(config.requires_identity("/public/a", &[]), Some(false));
    assert_eq!(config.requires_identity("/%70ublic/a", &[]), Some(true));
    assert_eq!(guards.requires_identity("/public/a"), Some(false));
    assert_eq!(guards.requires_identity("/%70ublic/a"), Some(true));

    assert_eq!(config.requires_identity("/jsonrpc", &[]), Some(true));
    assert_eq!(guards.requires_identity("/jsonrpc"), Some(true));
    assert_eq!(guards.requires_identity("/mcp"), Some(true));

    assert!(guards.requires_identity_for_request(&Method::GET, "/jsonrpc", "/jsonrpc"));
    assert!(!guards.requires_identity_for_request(&Method::POST, "/jsonrpc", "/jsonrpc"));
    assert!(guards.requires_identity_for_request(&Method::POST, "/%6asonrpc", "/jsonrpc"));
    assert!(!guards.requires_identity_for_request(&Method::POST, "/mcp", "/mcp"));

    let policy = PathPolicy::compile(
        &config,
        &[],
        vec![ProcedureTransportEndpoint::exact_post("/jsonrpc")],
    );
    assert!(policy.requires_identity_for_request(&Method::GET, "/jsonrpc", "/jsonrpc"));
    assert!(!policy.requires_identity_for_request(&Method::POST, "/jsonrpc", "/jsonrpc"));
}

#[test]
fn site_auth_policy_isolates_required_anonymous_and_passthrough_modes() {
    let mut value = AuthConfig::defaults();
    value["default_policy"] = serde_json::json!("anonymous");
    value["anonymous_paths"] = serde_json::json!(["/docs"]);
    value["required_paths"] = serde_json::json!(["/admin"]);
    value["passthrough_paths"] = serde_json::json!(["/webhook"]);
    let config: AuthConfig = serde_json::from_value(value).unwrap();

    let policy = PathPolicy::compile(
        &config,
        &[
            AnonymousRule::Exact("/account/login"),
            AnonymousRule::Prefix("/_livecell/assets"),
            AnonymousRule::PassthroughExact("/oauth/token"),
        ],
        vec![ProcedureTransportEndpoint::exact_post("/mcp")],
    );

    // Default 沿用全局 PathPolicy。
    assert_eq!(
        policy.mode_for_site_request(SiteAuthPolicy::Default, &Method::GET, "/docs", "/docs"),
        PathAuthMode::Anonymous
    );
    assert_eq!(
        policy.mode_for_site_request(SiteAuthPolicy::Default, &Method::GET, "/admin", "/admin"),
        PathAuthMode::Required
    );
    assert_eq!(
        policy.mode_for_site_request(SiteAuthPolicy::Default, &Method::POST, "/mcp", "/mcp"),
        PathAuthMode::Anonymous
    );

    // SiteAuthPolicy::Required 隔离全局 anonymous / default_policy，保留插件框架匿名/透传规则与已注册的 procedure 传输端点。
    assert_eq!(
        policy.mode_for_site_request(SiteAuthPolicy::Required, &Method::GET, "/", "/"),
        PathAuthMode::Required
    );
    assert_eq!(
        policy.mode_for_site_request(SiteAuthPolicy::Required, &Method::GET, "/docs", "/docs"),
        PathAuthMode::Required
    );
    assert_eq!(
        policy.mode_for_site_request(SiteAuthPolicy::Required, &Method::POST, "/mcp", "/mcp"),
        PathAuthMode::Anonymous
    );
    assert_eq!(
        policy.mode_for_site_request(SiteAuthPolicy::Required, &Method::GET, "/mcp", "/mcp"),
        PathAuthMode::Required
    );
    assert_eq!(
        policy.mode_for_site_request(SiteAuthPolicy::Required, &Method::POST, "/%6dcp", "/mcp"),
        PathAuthMode::Required
    );
    assert_eq!(
        policy.mode_for_site_request(
            SiteAuthPolicy::Required,
            &Method::GET,
            "/account/login",
            "/account/login"
        ),
        PathAuthMode::Anonymous
    );
    assert_eq!(
        policy.mode_for_site_request(
            SiteAuthPolicy::Required,
            &Method::GET,
            "/_livecell/assets/app.css",
            "/_livecell/assets/app.css"
        ),
        PathAuthMode::Anonymous
    );
    assert_eq!(
        policy.mode_for_site_request(
            SiteAuthPolicy::Required,
            &Method::GET,
            "/%5Flivecell/assets/app.css",
            "/_livecell/assets/app.css"
        ),
        PathAuthMode::Required
    );
    assert_eq!(
        policy.mode_for_site_request(
            SiteAuthPolicy::Required,
            &Method::POST,
            "/oauth/token",
            "/oauth/token"
        ),
        PathAuthMode::Passthrough
    );

    // SiteAuthPolicy::Anonymous 覆盖 required_paths，同时保留透传规则。
    assert_eq!(
        policy.mode_for_site_request(SiteAuthPolicy::Anonymous, &Method::GET, "/admin", "/admin"),
        PathAuthMode::Anonymous
    );
    assert_eq!(
        policy.mode_for_site_request(
            SiteAuthPolicy::Anonymous,
            &Method::POST,
            "/webhook/stripe",
            "/webhook/stripe"
        ),
        PathAuthMode::Passthrough
    );

    // SiteAuthPolicy::Passthrough 跳过全部认证。
    assert_eq!(
        policy.mode_for_site_request(
            SiteAuthPolicy::Passthrough,
            &Method::GET,
            "/admin",
            "/admin"
        ),
        PathAuthMode::Passthrough
    );
}

#[test]
fn percent_encoded_disguise_and_non_post_methods_never_bypass_path_policy() {
    use crate::proptest_support::run_cases;

    let methods = [
        Method::GET,
        Method::POST,
        Method::PUT,
        Method::DELETE,
        Method::PATCH,
        Method::HEAD,
        Method::OPTIONS,
    ];

    run_cases(256, 0x04ea_197e, |rng, seed| {
        let pub_seg = rng.ident(2, 8);
        let rpc_seg = rng.ident(2, 8);
        if pub_seg == rpc_seg {
            return;
        }
        let pub_prefix = format!("/{pub_seg}");
        let rpc_path = format!("/{rpc_seg}");

        let mut value = AuthConfig::defaults();
        value["default_policy"] = serde_json::json!("required");
        value["anonymous_paths"] = serde_json::json!([pub_prefix]);
        let config: AuthConfig = serde_json::from_value(value).unwrap();

        let default_guard = GuardName::new("user").unwrap();
        let guards = AuthGuards::new(
            default_guard.clone(),
            BTreeSet::from([default_guard]),
            BTreeMap::new(),
            &config,
            &Registered::default(),
            vec![ProcedureTransportEndpoint::exact_post(rpc_path.clone())],
        );

        let suffix = rng.ident(1, 6);
        let clean_public = format!("/{pub_seg}/{suffix}");
        assert_eq!(
            config.requires_identity(&clean_public, &[]),
            Some(false),
            "seed={seed}"
        );
        assert_eq!(
            guards.requires_identity(&clean_public),
            Some(false),
            "seed={seed}"
        );

        // 对公开前缀的任意 ASCII 字节做百分号编码伪装，均不可绕过身份要求。
        let idx = rng.usize(pub_seg.len());
        let byte = pub_seg.as_bytes()[idx];
        let disguised = format!(
            "/{}%{:02x}{}/{suffix}",
            &pub_seg[..idx],
            byte,
            &pub_seg[idx + 1..]
        );
        assert_eq!(
            config.requires_identity(&disguised, &[]),
            Some(true),
            "seed={seed} disguised={disguised}"
        );
        assert_eq!(
            guards.requires_identity(&disguised),
            Some(true),
            "seed={seed} disguised={disguised}"
        );

        // POST-only 桥接端点：纯路径入口始终需认证；仅精确 POST 且无编码伪装可放行。
        assert_eq!(
            guards.requires_identity(&rpc_path),
            Some(true),
            "seed={seed}"
        );
        let rpc_idx = rng.usize(rpc_seg.len());
        let rpc_byte = rpc_seg.as_bytes()[rpc_idx];
        let disguised_rpc = format!(
            "/{}%{:02x}{}",
            &rpc_seg[..rpc_idx],
            rpc_byte,
            &rpc_seg[rpc_idx + 1..]
        );
        for method in &methods {
            let requires = guards.requires_identity_for_request(method, &rpc_path, &rpc_path);
            assert_eq!(
                requires,
                *method != Method::POST,
                "seed={seed} method={method} rpc={rpc_path}"
            );
            assert!(
                guards.requires_identity_for_request(method, &disguised_rpc, &rpc_path),
                "seed={seed} disguised rpc must require identity: {disguised_rpc}"
            );
        }
    });
}

#[test]
fn method_exact_anonymous_rules_allow_only_declared_method_and_reject_encoded_bypass() {
    use kxed_web_site::SiteAuthPolicy;

    let mut value = AuthConfig::defaults();
    value["default_policy"] = serde_json::json!("required");
    let config: AuthConfig = serde_json::from_value(value).unwrap();
    let policy = PathPolicy::compile(
        &config,
        &[
            AnonymousRule::MethodExact("GET", "/_livecell"),
            AnonymousRule::MethodExact("GET", "/_livecell/stream"),
        ],
        Vec::new(),
    );

    assert_eq!(
        policy.mode_for_request(&Method::GET, "/_livecell", "/_livecell"),
        PathAuthMode::Anonymous
    );
    assert_eq!(
        policy.mode_for_request(&Method::GET, "/_livecell/stream", "/_livecell/stream"),
        PathAuthMode::Anonymous
    );
    assert_eq!(
        policy.mode_for_request(&Method::POST, "/_livecell", "/_livecell"),
        PathAuthMode::Required
    );
    assert_eq!(
        policy.mode_for_request(&Method::POST, "/_livecell/upload", "/_livecell/upload"),
        PathAuthMode::Required
    );
    // 百分号编码伪装不得绕过方法级精确规则。
    assert_eq!(
        policy.mode_for_request(&Method::GET, "/%5flivecell", "/_livecell"),
        PathAuthMode::Required
    );
    // 多域名后台 SiteAuthPolicy::Required 同样放行插件登记的方法级精确匿名路径，拒绝 POST 命令。
    assert_eq!(
        policy.mode_for_site_request(
            SiteAuthPolicy::Required,
            &Method::GET,
            "/_livecell",
            "/_livecell",
        ),
        PathAuthMode::Anonymous
    );
    assert_eq!(
        policy.mode_for_site_request(
            SiteAuthPolicy::Required,
            &Method::GET,
            "/_livecell/stream",
            "/_livecell/stream",
        ),
        PathAuthMode::Anonymous
    );
    assert_eq!(
        policy.mode_for_site_request(
            SiteAuthPolicy::Required,
            &Method::POST,
            "/_livecell",
            "/_livecell",
        ),
        PathAuthMode::Required
    );
}
