//! 泛域名主机模板解析与参数提取器：支持点分 `{name}` 标签匹配，禁止开放通配、端口、协议头与非法字符。

use super::group::FinalizedGroup;
use super::host::PatternHostEntry;
use super::host_dispatch::parse_host_label;
use super::{RouteGroup, Router};
use kxed_core::catch_route_conflict;
use kxed_core::command::RouteKind;
use kxed_web_site::HostCaptures;
use std::collections::{BTreeMap, HashSet};

const MAX_PARAM_NAME_BYTES: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
enum PatternSegment {
    Literal(String),
    Param(String),
}

/// 经启动期校验与规范化的点分域名模板（例如 `{slug}.{role}.binedge.net`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HostPatternMatcher {
    canonical: String,
    segments: Vec<PatternSegment>,
    literal_count: usize,
}

impl HostPatternMatcher {
    /// 解析并校验点分域名模板：参数段须整段为 `{name}`（`[a-z][a-z0-9_]*`、1..=32 字节、模板内不重名），
    /// 至少包含 1 个参数段且最后至少有 1 个固定静态后缀段；固定段按主机名规则小写规范化。
    pub(crate) fn parse(raw: &str) -> Result<Self, String> {
        if raw.is_empty() {
            return Err("host pattern must not be empty".to_owned());
        }
        if raw
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
        {
            return Err(format!(
                "host pattern {raw:?} must not contain whitespace or control characters"
            ));
        }
        if raw.contains("://")
            || raw.contains('/')
            || raw.contains('\\')
            || raw.contains('?')
            || raw.contains('#')
            || raw.contains('@')
        {
            return Err(format!(
                "host pattern {raw:?} must be a bare host template without scheme, path, query, or userinfo"
            ));
        }
        if raw.contains('*') {
            return Err(format!(
                "host pattern {raw:?} must use named {{param}} labels instead of '*' wildcards"
            ));
        }
        if raw.contains(':') || raw.contains('[') || raw.contains(']') {
            return Err(format!(
                "host pattern {raw:?} must not include a port or IPv6 literal"
            ));
        }
        if raw.starts_with('.') || raw.ends_with('.') {
            return Err(format!(
                "host pattern {raw:?} must not start or end with '.'"
            ));
        }

        let mut segments = Vec::new();
        let mut seen_params = HashSet::new();
        let mut canonical_parts = Vec::new();
        let mut literal_count = 0usize;
        let mut param_count = 0usize;

        for label in raw.split('.') {
            if label.is_empty() {
                return Err(format!(
                    "host pattern {raw:?} must not contain empty labels"
                ));
            }
            if label.contains('{') || label.contains('}') {
                let name = parse_param_label(raw, label)?;
                if !seen_params.insert(name.to_owned()) {
                    return Err(format!(
                        "host pattern {raw:?} defines duplicate parameter {name:?}"
                    ));
                }
                canonical_parts.push(format!("{{{name}}}"));
                segments.push(PatternSegment::Param(name.to_owned()));
                param_count += 1;
            } else {
                let normalized = parse_host_label(label).ok_or_else(|| {
                    format!("host pattern {raw:?} contains invalid static label {label:?}")
                })?;
                canonical_parts.push(normalized.clone());
                segments.push(PatternSegment::Literal(normalized));
                literal_count += 1;
            }
        }

        if param_count == 0 {
            return Err(format!(
                "host pattern {raw:?} must contain at least one {{param}} segment (use Router::host for exact hosts)"
            ));
        }
        if !matches!(segments.last(), Some(PatternSegment::Literal(_))) {
            return Err(format!(
                "host pattern {raw:?} must end with at least one static suffix label"
            ));
        }

        Ok(Self {
            canonical: canonical_parts.join("."),
            segments,
            literal_count,
        })
    }

    /// 规范化后的模板文本（静态段已小写化）。
    pub(crate) fn pattern(&self) -> &str {
        &self.canonical
    }

    /// 模板中固定静态段数量，用于同段数匹配时的优先级排序（固定段多者优先）。
    pub(crate) fn literal_count(&self) -> usize {
        self.literal_count
    }

    /// 零分配判定已规范化的入站主机名是否命中当前模板。
    pub(crate) fn matches_host(&self, host: &str) -> bool {
        if host.is_empty() || host.starts_with('[') {
            return false;
        }
        let mut labels = host.split('.');
        for segment in &self.segments {
            let Some(label) = labels.next() else {
                return false;
            };
            if let PatternSegment::Literal(expected) = segment {
                if label != expected {
                    return false;
                }
            }
        }
        labels.next().is_none()
    }

    /// 匹配已规范化的入站主机名并提取全部命名参数。
    pub(crate) fn extract(&self, host: &str) -> Option<HostCaptures> {
        if host.is_empty() || host.starts_with('[') {
            return None;
        }
        let mut labels = host.split('.');
        let mut params = BTreeMap::new();
        for segment in &self.segments {
            let label = labels.next()?;
            match segment {
                PatternSegment::Literal(expected) => {
                    if label != expected {
                        return None;
                    }
                }
                PatternSegment::Param(name) => {
                    params.insert(name.clone(), label.to_owned());
                }
            }
        }
        labels.next().is_none().then(|| HostCaptures::new(params))
    }
}

fn parse_param_label<'a>(raw: &str, label: &'a str) -> Result<&'a str, String> {
    let inner = label
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .filter(|name| !name.contains('{') && !name.contains('}'))
        .ok_or_else(|| {
            format!(
                "host pattern {raw:?} has invalid parameter segment {label:?} (each parameter must occupy a whole label like \"{{slug}}\")"
            )
        })?;
    if !is_valid_param_name(inner) {
        return Err(format!(
            "host pattern {raw:?} has invalid parameter name {inner:?} (must match [a-z][a-z0-9_]* within 1..={MAX_PARAM_NAME_BYTES} bytes)"
        ));
    }
    Ok(inner)
}

fn is_valid_param_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_PARAM_NAME_BYTES {
        return false;
    }
    bytes[0].is_ascii_lowercase()
        && bytes[1..]
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'_')
}

impl Router {
    /// 按点分命名参数模板注册独立隔离的泛域名路由子树（例如 `"{slug}.{role}.binedge.net"`），匹配成功后向请求扩展注入 [`crate::http::extract::HostCaptures`]。
    /// 精确 Host 永远优先于模板；多个模板按固定静态段数多者优先、同固定段数按注册先后匹配；命中后严格隔离在该子树内，绝不回退默认路由树。
    pub fn host_pattern(
        &mut self,
        pattern: &str,
        configure: impl FnOnce(&mut RouteGroup),
    ) -> &mut Self {
        let matcher = match HostPatternMatcher::parse(pattern) {
            Ok(matcher) => matcher,
            Err(reason) => {
                self.startup_errors
                    .push(format!("Router::host_pattern({pattern:?}): {reason}"));
                return self;
            }
        };
        let label = format!("host_pattern {:?}", matcher.pattern());
        let Some(finalized) = self.build_host_group(&label, configure) else {
            return self;
        };
        let FinalizedGroup {
            inner,
            ws,
            mut table,
            error_formatters,
            site_policies,
            #[cfg(feature = "openapi")]
            api_docs,
        } = finalized;
        let inner = Router::apply_error_formatters(inner, error_formatters);

        if let Some(existing) = self
            .host_patterns
            .iter_mut()
            .find(|entry| entry.matcher.pattern() == matcher.pattern())
        {
            let pattern_text = matcher.pattern().to_owned();
            for route in ws {
                if existing.ws.iter().any(|known| known.path == route.path) {
                    self.startup_errors.push(format!(
                        "duplicate WebSocket route {} for host pattern {pattern_text:?}",
                        route.path
                    ));
                    table.retain(|info| info.kind != RouteKind::Ws || info.path != route.path);
                } else {
                    existing.ws.push(route);
                }
            }
            let current = existing.inner.clone();
            match catch_route_conflict(move || current.merge(inner)) {
                Ok(merged) => {
                    existing.inner = merged;
                    existing.table.extend(table);
                    existing.site_policies.merge_from(site_policies);
                    #[cfg(feature = "openapi")]
                    self.api_docs.merge(api_docs);
                }
                Err(reason) => self.startup_errors.push(format!(
                    "conflicting routes for host pattern {pattern_text:?}: {reason}"
                )),
            }
            return self;
        }

        self.host_patterns.push(PatternHostEntry {
            matcher,
            inner,
            ws,
            table,
            site_policies,
        });
        #[cfg(feature = "openapi")]
        self.api_docs.merge(api_docs);
        self
    }
}
