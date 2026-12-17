use super::AnonymousRule;
use crate::auth::{AuthConfig, AuthPolicy};
use axum::http::Method;
use kxed_core::{canonical_path, PathPrefixTable};
use kxed_runtime::procedure::{ProcedureTransportEndpoint, RPC_CLIENT_PATH, RPC_WS_PATH};
use kxed_web_site::SiteAuthPolicy;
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
    plugin_rules: PathPrefixTable<PathAuthMode>,
    exact: BTreeSet<Box<str>>,
    method_exact: BTreeSet<(Box<str>, Box<str>)>,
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
        let plugin_prefixes: Vec<(&str, PathAuthMode)> = registered
            .iter()
            .filter_map(|rule| match rule {
                AnonymousRule::Prefix(prefix) => Some((*prefix, PathAuthMode::Anonymous)),
                AnonymousRule::PassthroughPrefix(prefix) => {
                    Some((*prefix, PathAuthMode::Passthrough))
                }
                AnonymousRule::Exact(_)
                | AnonymousRule::MethodExact(_, _)
                | AnonymousRule::PassthroughExact(_) => None,
            })
            .collect();
        let exact = registered
            .iter()
            .filter_map(|rule| match rule {
                AnonymousRule::Exact(path) => Some(Box::from(*path)),
                _ => None,
            })
            .collect();
        let method_exact = registered
            .iter()
            .filter_map(|rule| match rule {
                AnonymousRule::MethodExact(method, path) => {
                    Some((Box::from(*method), Box::from(*path)))
                }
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
                anonymous
                    .chain(required)
                    .chain(passthrough)
                    .chain(plugin_prefixes.iter().copied()),
            ),
            plugin_rules: PathPrefixTable::new(plugin_prefixes),
            exact,
            method_exact,
            passthrough_exact,
            transports,
        }
    }

    /// 结合前置站点策略判定 HTTP 请求的准入模式；未声明站点覆写时沿用全局 `PathPolicy`。
    pub(crate) fn mode_for_site_request(
        &self,
        site_auth: SiteAuthPolicy,
        method: &Method,
        raw_path: &str,
        canonical_path: &str,
    ) -> PathAuthMode {
        match site_auth {
            SiteAuthPolicy::Default => self.mode_for_request(method, raw_path, canonical_path),
            SiteAuthPolicy::Passthrough => PathAuthMode::Passthrough,
            SiteAuthPolicy::Anonymous => {
                if self.mode_for_request(method, raw_path, canonical_path)
                    == PathAuthMode::Passthrough
                {
                    PathAuthMode::Passthrough
                } else {
                    PathAuthMode::Anonymous
                }
            }
            SiteAuthPolicy::Required => {
                self.mode_for_site_required(method, raw_path, canonical_path)
            }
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

    /// 站点显式声明 `SiteAuthPolicy::Required` 时跳过全局 `default_policy`、`anonymous_paths` 与其他域名的公开 procedure 匹配，
    /// 仅放行插件登记的框架匿名/透传路径及框架保留 RPC 客户端与 WS 握手端点。
    fn mode_for_site_required(
        &self,
        method: &Method,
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
        if let Some(mode) = self.match_method_exact(method, wire_path, canonical_path) {
            return mode;
        }
        if let Some((prefix, &mode)) = self.plugin_rules.get_matched(canonical_path) {
            return if kxed_core::matches_path_prefix(wire_path, prefix) {
                mode
            } else {
                PathAuthMode::Required
            };
        }
        if ((*method == Method::GET || *method == Method::HEAD)
            && canonical_path == RPC_CLIENT_PATH
            && wire_path == RPC_CLIENT_PATH)
            || (*method == Method::GET && canonical_path == RPC_WS_PATH && wire_path == RPC_WS_PATH)
        {
            return PathAuthMode::Anonymous;
        }
        PathAuthMode::Required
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
        if let Some(mode) =
            self.match_method_exact(method.unwrap_or(&Method::GET), wire_path, canonical_path)
        {
            return mode;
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

    fn match_method_exact(
        &self,
        method: &Method,
        wire_path: &str,
        canonical_path: &str,
    ) -> Option<PathAuthMode> {
        let method = method.as_str();
        let has_canonical = self
            .method_exact
            .iter()
            .any(|(m, p)| m.as_ref() == method && p.as_ref() == canonical_path);
        if !has_canonical {
            return None;
        }
        let has_wire = self
            .method_exact
            .iter()
            .any(|(m, p)| m.as_ref() == method && p.as_ref() == wire_path);
        Some(if has_wire {
            PathAuthMode::Anonymous
        } else {
            PathAuthMode::Required
        })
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
