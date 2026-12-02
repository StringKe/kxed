use super::AnonymousRule;
use crate::auth::{AuthConfig, AuthPolicy};
use axum::http::Method;
use kxed_core::{canonical_path, PathPrefixTable};
use kxed_runtime::procedure::ProcedureTransportEndpoint;
use std::collections::BTreeSet;

pub(crate) struct PathPolicy {
    default: AuthPolicy,
    rules: PathPrefixTable<AuthPolicy>,
    exact: BTreeSet<Box<str>>,
    transports: Vec<ProcedureTransportEndpoint>,
}

impl PathPolicy {
    /// 编译路径准入策略：精确匿名路径优先于前缀表，同长度前缀中显式配置的 `required_paths` 覆盖插件登记前缀。
    pub(crate) fn compile(
        config: &AuthConfig,
        registered: &[AnonymousRule<'_>],
        transports: Vec<ProcedureTransportEndpoint>,
    ) -> Self {
        let anonymous = config
            .anonymous_paths
            .iter()
            .map(|prefix| (prefix.as_str(), AuthPolicy::Anonymous));
        let required = config
            .required_paths
            .iter()
            .map(|prefix| (prefix.as_str(), AuthPolicy::Required));
        let prefixes = registered.iter().filter_map(|rule| match rule {
            AnonymousRule::Prefix(prefix) => Some((*prefix, AuthPolicy::Anonymous)),
            AnonymousRule::Exact(_) => None,
        });
        let exact = registered
            .iter()
            .filter_map(|rule| match rule {
                AnonymousRule::Exact(path) => Some(Box::from(*path)),
                AnonymousRule::Prefix(_) => None,
            })
            .collect();
        Self {
            default: config.default_policy,
            rules: PathPrefixTable::new(anonymous.chain(required).chain(prefixes)),
            exact,
            transports,
        }
    }

    /// 判定 HTTP 请求是否要求已认证身份：匿名放行时同时要求未解码路径匹配静态规则，防止百分号编码绕过认证落入动态参数或回退路由。
    pub(crate) fn requires_identity_for_request(
        &self,
        method: &Method,
        raw_path: &str,
        canonical_path: &str,
    ) -> bool {
        self.requires_identity_raw_and_canonical(Some(method), raw_path, canonical_path)
    }

    fn requires_identity_raw_and_canonical(
        &self,
        method: Option<&Method>,
        raw_path: &str,
        canonical_path: &str,
    ) -> bool {
        let Some(wire_path) = kxed_core::decode_non_ascii_path(raw_path) else {
            return true;
        };
        let wire_path = wire_path.as_ref();
        if self.exact.contains(canonical_path) {
            return !self.exact.contains(wire_path);
        }
        if let Some((prefix, &policy)) = self.rules.get_matched(canonical_path) {
            return match policy {
                AuthPolicy::Required => true,
                AuthPolicy::Anonymous => !kxed_core::matches_path_prefix(wire_path, prefix),
            };
        }
        let public = match method {
            Some(method) => {
                kxed_runtime::procedure::matches_public_http_request(
                    method,
                    wire_path,
                    canonical_path,
                ) || self
                    .transports
                    .iter()
                    .any(|endpoint| endpoint.matches_request(method, wire_path, canonical_path))
            }
            None => {
                (wire_path == canonical_path
                    && kxed_runtime::procedure::matches_public_rpc_or_asset(canonical_path))
                    || kxed_runtime::procedure::matches_public_http_request(
                        &Method::GET,
                        wire_path,
                        canonical_path,
                    )
            }
        };
        if public {
            return false;
        }
        self.default == AuthPolicy::Required
    }
}

impl AuthConfig {
    /// 在启动前仅凭配置与插件登记规则（`registered`）判定路径是否要求认证身份，结论与 [`crate::auth::AuthGuards::requires_identity`] 一致。
    /// 该纯路径入口仅覆盖 `GET` 与基础 RPC/资源前缀；非 `GET` 公开 REST mutation 及 `POST`-only 桥接端点（如 `/jsonrpc`、`/mcp`）以请求期 `requires_identity_for_request` 为准。
    pub fn requires_identity(
        &self,
        raw_path: &str,
        registered: &[AnonymousRule<'_>],
    ) -> Option<bool> {
        canonical_path(raw_path).map(|canonical| {
            PathPolicy::compile(self, registered, Vec::new())
                .requires_identity_raw_and_canonical(None, raw_path, &canonical)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::PathPolicy;
    use crate::auth::layer::anonymous::Registered;
    use crate::auth::{AuthConfig, AuthGuards};
    use axum::http::Method;
    use kxed_core::{ConfigSection, GuardName};
    use kxed_runtime::procedure::ProcedureTransportEndpoint;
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
}
