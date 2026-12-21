mod host_rules;

use super::locale_strip::{current_request_scope, strip_locale_prefix};
use super::AnonymousRule;
use crate::auth::{AuthConfig, AuthPolicy};
use axum::http::Method;
use host_rules::{compile_registered, match_exact_sets, HostPathRules};
use kxed_core::{canonical_path, PathPrefixTable};
use kxed_runtime::procedure::{ProcedureTransportEndpoint, RPC_CLIENT_PATH, RPC_WS_PATH};
use kxed_web_site::SiteAuthPolicy;
use std::collections::{BTreeSet, HashMap};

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
    passthrough_method_exact: BTreeSet<(Box<str>, Box<str>)>,
    host_rules: HashMap<String, HostPathRules>,
    transports: Vec<ProcedureTransportEndpoint>,
}

impl PathPolicy {
    /// 编译路径准入策略：Host 作用域规则与精确规则优先于前缀表，同长度前缀中显式配置的 `required_paths` 覆盖插件登记前缀。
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
        let compiled = compile_registered(registered);
        Self {
            default: config.default_policy,
            rules: PathPrefixTable::new(
                anonymous
                    .chain(required)
                    .chain(passthrough)
                    .chain(compiled.plugin_prefixes.iter().copied()),
            ),
            plugin_rules: PathPrefixTable::new(compiled.plugin_prefixes),
            exact: compiled.exact,
            method_exact: compiled.method_exact,
            passthrough_exact: compiled.passthrough_exact,
            passthrough_method_exact: compiled.passthrough_method_exact,
            host_rules: compiled.host_rules,
            transports,
        }
    }

    /// 结合前置站点策略与当前线程作用域内的 Host/Locale 判定 HTTP 请求准入模式。
    pub(crate) fn mode_for_site_request(
        &self,
        site_auth: SiteAuthPolicy,
        method: &Method,
        raw_path: &str,
        canonical_path: &str,
    ) -> PathAuthMode {
        let (host, locales) = current_request_scope();
        self.mode_for_site_request_with_context(
            site_auth,
            host.as_deref(),
            locales.as_deref(),
            method,
            raw_path,
            canonical_path,
        )
    }

    /// 显式指定请求 Host 与站点支持语言集合，判定 HTTP 请求的准入模式（需认证 / 匿名 / 透传）。
    pub(crate) fn mode_for_site_request_with_context(
        &self,
        site_auth: SiteAuthPolicy,
        host: Option<&str>,
        locales: Option<&[String]>,
        method: &Method,
        raw_path: &str,
        canonical_path: &str,
    ) -> PathAuthMode {
        match site_auth {
            SiteAuthPolicy::Default => {
                self.mode_raw_and_canonical(Some(method), host, locales, raw_path, canonical_path)
            }
            SiteAuthPolicy::Passthrough => PathAuthMode::Passthrough,
            SiteAuthPolicy::Anonymous => {
                if self.mode_raw_and_canonical(
                    Some(method),
                    host,
                    locales,
                    raw_path,
                    canonical_path,
                ) == PathAuthMode::Passthrough
                {
                    PathAuthMode::Passthrough
                } else {
                    PathAuthMode::Anonymous
                }
            }
            SiteAuthPolicy::Required => self.mode_for_site_required_with_context(
                host,
                locales,
                method,
                raw_path,
                canonical_path,
            ),
        }
    }

    /// 判定 HTTP 请求的准入模式（需认证 / 可选匿名 / 凭据透传）；放行或透传均要求未解码路径同步匹配静态规则，防百分号编码绕过。
    pub(crate) fn mode_for_request(
        &self,
        method: &Method,
        raw_path: &str,
        canonical_path: &str,
    ) -> PathAuthMode {
        self.mode_raw_and_canonical(Some(method), None, None, raw_path, canonical_path)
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

    /// `SiteAuthPolicy::Required` 隔离全局 `default_policy`、`anonymous_paths` 及其他站点的 Host 规则，
    /// 保留本 Host 与全局框架匿名/透传规则、RPC 客户端/WS 与注册的 procedure 传输端点（`/mcp`、`/jsonrpc`、gRPC），并支持剥离 `/{locale}` 前缀。
    fn mode_for_site_required_with_context(
        &self,
        host: Option<&str>,
        locales: Option<&[String]>,
        method: &Method,
        raw_path: &str,
        canonical_path: &str,
    ) -> PathAuthMode {
        let Some(wire_path) = kxed_core::decode_non_ascii_path(raw_path) else {
            return PathAuthMode::Required;
        };
        let wire_path = wire_path.as_ref();
        if let Some(mode) = self.match_site_required_once(host, method, wire_path, canonical_path) {
            return mode;
        }
        if let Some((stripped_wire, stripped_canonical)) =
            strip_locale_prefix(wire_path, canonical_path, locales)
        {
            if let Some(mode) =
                self.match_site_required_once(host, method, stripped_wire, stripped_canonical)
            {
                return mode;
            }
        }
        PathAuthMode::Required
    }

    fn match_site_required_once(
        &self,
        host: Option<&str>,
        method: &Method,
        wire_path: &str,
        canonical_path: &str,
    ) -> Option<PathAuthMode> {
        if let Some(mode) = self.match_host_rules(host, Some(method), wire_path, canonical_path) {
            return Some(mode);
        }
        if let Some(mode) = match_exact_sets(
            &self.passthrough_exact,
            &self.passthrough_method_exact,
            &self.exact,
            &self.method_exact,
            Some(method),
            wire_path,
            canonical_path,
        ) {
            return Some(mode);
        }
        if let Some((prefix, &mode)) = self.plugin_rules.get_matched(canonical_path) {
            return Some(if kxed_core::matches_path_prefix(wire_path, prefix) {
                mode
            } else {
                PathAuthMode::Required
            });
        }
        if is_framework_rpc_asset(method, wire_path, canonical_path)
            || self
                .transports
                .iter()
                .any(|endpoint| endpoint.matches_request(method, wire_path, canonical_path))
        {
            return Some(PathAuthMode::Anonymous);
        }
        None
    }

    fn mode_raw_and_canonical(
        &self,
        method: Option<&Method>,
        host: Option<&str>,
        locales: Option<&[String]>,
        raw_path: &str,
        canonical_path: &str,
    ) -> PathAuthMode {
        let Some(wire_path) = kxed_core::decode_non_ascii_path(raw_path) else {
            return PathAuthMode::Required;
        };
        let wire_path = wire_path.as_ref();
        if let Some(mode) = self.match_default_once(method, host, wire_path, canonical_path) {
            return mode;
        }
        if let Some((stripped_wire, stripped_canonical)) =
            strip_locale_prefix(wire_path, canonical_path, locales)
        {
            if let Some(mode) =
                self.match_default_once(method, host, stripped_wire, stripped_canonical)
            {
                return mode;
            }
        }
        PathAuthMode::from(self.default)
    }

    fn match_default_once(
        &self,
        method: Option<&Method>,
        host: Option<&str>,
        wire_path: &str,
        canonical_path: &str,
    ) -> Option<PathAuthMode> {
        if let Some(mode) = self.match_host_rules(host, method, wire_path, canonical_path) {
            return Some(mode);
        }
        if let Some(mode) = match_exact_sets(
            &self.passthrough_exact,
            &self.passthrough_method_exact,
            &self.exact,
            &self.method_exact,
            method,
            wire_path,
            canonical_path,
        ) {
            return Some(mode);
        }
        if let Some((prefix, &mode)) = self.rules.get_matched(canonical_path) {
            return Some(match mode {
                PathAuthMode::Required => PathAuthMode::Required,
                PathAuthMode::Anonymous | PathAuthMode::Passthrough => {
                    if kxed_core::matches_path_prefix(wire_path, prefix) {
                        mode
                    } else {
                        PathAuthMode::Required
                    }
                }
            });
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
        public.then_some(PathAuthMode::Anonymous)
    }

    fn match_host_rules(
        &self,
        host: Option<&str>,
        method: Option<&Method>,
        wire_path: &str,
        canonical_path: &str,
    ) -> Option<PathAuthMode> {
        let host = host?;
        let rules = self.host_rules.get(host)?;
        rules.match_exact_or_prefix(method, wire_path, canonical_path)
    }
}

fn is_framework_rpc_asset(method: &Method, wire_path: &str, canonical_path: &str) -> bool {
    ((*method == Method::GET || *method == Method::HEAD)
        && canonical_path == RPC_CLIENT_PATH
        && wire_path == RPC_CLIENT_PATH)
        || (*method == Method::GET && canonical_path == RPC_WS_PATH && wire_path == RPC_WS_PATH)
}

impl AuthConfig {
    /// 在启动前仅凭配置与插件登记规则（`registered`）判定路径是否要求认证身份，结论与 [`crate::auth::AuthGuards::requires_identity`] 一致。
    pub fn requires_identity(
        &self,
        raw_path: &str,
        registered: &[AnonymousRule<'_>],
    ) -> Option<bool> {
        canonical_path(raw_path).map(|canonical| {
            PathPolicy::compile(self, registered, Vec::new())
                .mode_raw_and_canonical(None, None, None, raw_path, &canonical)
                == PathAuthMode::Required
        })
    }
}
