use super::AnonymousRule;
use crate::auth::{AuthConfig, AuthPolicy};
use axum::http::Method;
use kxed_core::{canonical_path, PathPrefixTable};
use kxed_runtime::procedure::ProcedureTransportEndpoint;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathAuthMode {
    Required,
    Anonymous,
    Passthrough,
}

impl From<AuthPolicy> for PathAuthMode {
    fn from(policy: AuthPolicy) -> Self {
        match policy {
            AuthPolicy::Required => Self::Required,
            AuthPolicy::Anonymous => Self::Anonymous,
        }
    }
}

pub(crate) struct PathPolicy {
    default: AuthPolicy,
    rules: PathPrefixTable<PathAuthMode>,
    exact: BTreeSet<Box<str>>,
    passthrough_exact: BTreeSet<Box<str>>,
    transports: Vec<ProcedureTransportEndpoint>,
}

impl PathPolicy {
    /// 编译路径准入策略：精确透传/匿名路径优先于前缀表，同长度前缀中显式配置的 `required_paths` 覆盖插件登记前缀。
    pub(crate) fn compile(
        config: &AuthConfig,
        registered: &[AnonymousRule<'_>],
        transports: Vec<ProcedureTransportEndpoint>,
    ) -> Self {
        let anonymous = config
            .anonymous_paths
            .iter()
            .map(|prefix| (prefix.as_str(), PathAuthMode::Anonymous));
        let required = config
            .required_paths
            .iter()
            .map(|prefix| (prefix.as_str(), PathAuthMode::Required));
        let passthrough = config
            .passthrough_paths
            .iter()
            .map(|prefix| (prefix.as_str(), PathAuthMode::Passthrough));
        let prefixes = registered.iter().filter_map(|rule| match rule {
            AnonymousRule::Prefix(prefix) => Some((*prefix, PathAuthMode::Anonymous)),
            AnonymousRule::PassthroughPrefix(prefix) => Some((*prefix, PathAuthMode::Passthrough)),
            AnonymousRule::Exact(_) | AnonymousRule::PassthroughExact(_) => None,
        });
        let exact = registered
            .iter()
            .filter_map(|rule| match rule {
                AnonymousRule::Exact(path) => Some(Box::from(*path)),
                _ => None,
            })
            .collect();
        let passthrough_exact = registered
            .iter()
            .filter_map(|rule| match rule {
                AnonymousRule::PassthroughExact(path) => Some(Box::from(*path)),
                _ => None,
            })
            .collect();
        Self {
            default: config.default_policy,
            rules: PathPrefixTable::new(
                anonymous.chain(required).chain(passthrough).chain(prefixes),
            ),
            exact,
            passthrough_exact,
            transports,
        }
    }

    /// 判定 HTTP 请求的准入模式（需认证 / 可选匿名 / 凭据透传）；放行或透传均要求未解码路径同步匹配静态规则，防百分号编码绕过。
    pub(crate) fn mode_for_request(
        &self,
        method: &Method,
        raw_path: &str,
        canonical_path: &str,
    ) -> PathAuthMode {
        self.mode_raw_and_canonical(Some(method), raw_path, canonical_path)
    }

    /// 判定 HTTP 请求是否要求已认证身份：匿名与透传路径均返回 `false`。
    pub(crate) fn requires_identity_for_request(
        &self,
        method: &Method,
        raw_path: &str,
        canonical_path: &str,
    ) -> bool {
        self.mode_for_request(method, raw_path, canonical_path) == PathAuthMode::Required
    }

    fn mode_raw_and_canonical(
        &self,
        method: Option<&Method>,
        raw_path: &str,
        canonical_path: &str,
    ) -> PathAuthMode {
        let Some(wire_path) = kxed_core::decode_non_ascii_path(raw_path) else {
            return PathAuthMode::Required;
        };
        let wire_path = wire_path.as_ref();
        if self.passthrough_exact.contains(canonical_path) {
            return if self.passthrough_exact.contains(wire_path) {
                PathAuthMode::Passthrough
            } else {
                PathAuthMode::Required
            };
        }
        if self.exact.contains(canonical_path) {
            return if self.exact.contains(wire_path) {
                PathAuthMode::Anonymous
            } else {
                PathAuthMode::Required
            };
        }
        if let Some((prefix, &mode)) = self.rules.get_matched(canonical_path) {
            return match mode {
                PathAuthMode::Required => PathAuthMode::Required,
                PathAuthMode::Anonymous | PathAuthMode::Passthrough => {
                    if kxed_core::matches_path_prefix(wire_path, prefix) {
                        mode
                    } else {
                        PathAuthMode::Required
                    }
                }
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
            return PathAuthMode::Anonymous;
        }
        PathAuthMode::from(self.default)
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
                .mode_raw_and_canonical(None, raw_path, &canonical)
                == PathAuthMode::Required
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
}
