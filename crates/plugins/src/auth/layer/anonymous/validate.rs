use super::{AnonymousRule, Registry};
use crate::auth::AuthConfig;
use crate::auth::config::MAX_PATH_RULES;
use crate::auth::plugin::LoginPage;
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::{GuardName, parse_authority};
use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv6Addr;

#[derive(Default)]
pub(crate) struct Registered {
    prefixes: Vec<String>,
    exact: Vec<String>,
    method_exact: Vec<(String, String)>,
    passthrough_prefixes: Vec<String>,
    passthrough_exact: Vec<String>,
    passthrough_method_exact: Vec<(String, String)>,
    host_prefixes: Vec<(String, String)>,
    host_exact: Vec<(String, String)>,
    host_method_exact: Vec<(String, String, String)>,
    host_passthrough_prefixes: Vec<(String, String)>,
    host_passthrough_exact: Vec<(String, String)>,
    host_passthrough_method_exact: Vec<(String, String, String)>,
    pub(crate) login_pages: BTreeMap<GuardName, LoginPage>,
}

impl Registered {
    pub(crate) fn rules(&self) -> Vec<AnonymousRule<'_>> {
        let mut out = Vec::new();
        out.extend(self.prefixes.iter().map(|p| AnonymousRule::Prefix(p)));
        out.extend(self.exact.iter().map(|p| AnonymousRule::Exact(p)));
        out.extend(
            self.method_exact
                .iter()
                .map(|(m, p)| AnonymousRule::MethodExact(m, p)),
        );
        out.extend(
            self.passthrough_prefixes
                .iter()
                .map(|p| AnonymousRule::PassthroughPrefix(p)),
        );
        out.extend(
            self.passthrough_exact
                .iter()
                .map(|p| AnonymousRule::PassthroughExact(p)),
        );
        out.extend(
            self.passthrough_method_exact
                .iter()
                .map(|(m, p)| AnonymousRule::PassthroughMethodExact(m, p)),
        );
        out.extend(
            self.host_prefixes
                .iter()
                .map(|(host, prefix)| AnonymousRule::HostPrefix { host, prefix }),
        );
        out.extend(
            self.host_exact
                .iter()
                .map(|(host, path)| AnonymousRule::HostExact { host, path }),
        );
        out.extend(
            self.host_method_exact
                .iter()
                .map(|(host, method, path)| AnonymousRule::HostMethodExact { host, method, path }),
        );
        out.extend(
            self.host_passthrough_prefixes
                .iter()
                .map(|(host, prefix)| AnonymousRule::HostPassthroughPrefix { host, prefix }),
        );
        out.extend(
            self.host_passthrough_exact
                .iter()
                .map(|(host, path)| AnonymousRule::HostPassthroughExact { host, path }),
        );
        out.extend(
            self.host_passthrough_method_exact
                .iter()
                .map(
                    |(host, method, path)| AnonymousRule::HostPassthroughMethodExact {
                        host,
                        method,
                        path,
                    },
                ),
        );
        out
    }
}

pub(super) fn seal_registry(
    registry: &Registry,
    config: &AuthConfig,
    login_pages: BTreeMap<GuardName, LoginPage>,
) -> PluginResult<Registered> {
    let mut exact = registry.exact.clone();
    exact.extend(login_pages.values().map(|page| page.login.clone()));
    check_conflicts(registry, &exact, config)?;
    let added = |paths: &BTreeSet<String>, existing: &[String]| -> Vec<String> {
        paths
            .iter()
            .filter(|path| !existing.contains(path))
            .cloned()
            .collect()
    };
    let method_exact: Vec<(String, String)> = registry
        .method_exact
        .iter()
        .filter(|(_, path)| !config.anonymous_paths.contains(path) && !exact.contains(path))
        .cloned()
        .collect();
    let registered = Registered {
        prefixes: added(&registry.prefixes, &config.anonymous_paths),
        exact: added(&exact, &config.anonymous_paths),
        method_exact,
        passthrough_prefixes: added(&registry.passthrough_prefixes, &config.passthrough_paths),
        passthrough_exact: added(&registry.passthrough_exact, &config.passthrough_paths),
        passthrough_method_exact: registry.passthrough_method_exact.iter().cloned().collect(),
        host_prefixes: registry.host_prefixes.iter().cloned().collect(),
        host_exact: registry.host_exact.iter().cloned().collect(),
        host_method_exact: registry.host_method_exact.iter().cloned().collect(),
        host_passthrough_prefixes: registry.host_passthrough_prefixes.iter().cloned().collect(),
        host_passthrough_exact: registry.host_passthrough_exact.iter().cloned().collect(),
        host_passthrough_method_exact: registry
            .host_passthrough_method_exact
            .iter()
            .cloned()
            .collect(),
        login_pages,
    };
    let total = config.anonymous_paths.len()
        + config.required_paths.len()
        + config.passthrough_paths.len()
        + registered.rules().len();
    if total > MAX_PATH_RULES {
        return Err(format!(
            "authentication path rules exceed {MAX_PATH_RULES} entries including plugin-registered anonymous paths"
        )
        .into());
    }
    Ok(registered)
}

fn check_conflicts(
    registry: &Registry,
    exact: &BTreeSet<String>,
    config: &AuthConfig,
) -> PluginResult {
    let required_conflict = registry
        .prefixes
        .iter()
        .chain(exact)
        .chain(registry.method_exact.iter().map(|(_, path)| path))
        .chain(&registry.passthrough_prefixes)
        .chain(&registry.passthrough_exact)
        .chain(
            registry
                .passthrough_method_exact
                .iter()
                .map(|(_, path)| path),
        )
        .find(|path| config.required_paths.contains(path));
    if let Some(conflict) = required_conflict {
        return Err(PluginError::config(format!(
            "path {conflict} is registered as anonymous/passthrough by a plugin and also listed in auth.required_paths: remove it from auth.required_paths"
        )));
    }
    let passthrough_conflict = registry
        .passthrough_prefixes
        .iter()
        .chain(&registry.passthrough_exact)
        .chain(
            registry
                .passthrough_method_exact
                .iter()
                .map(|(_, path)| path),
        )
        .find(|path| {
            config.anonymous_paths.contains(path)
                || registry.prefixes.contains(*path)
                || exact.contains(*path)
                || registry.method_exact.iter().any(|(_, p)| p == *path)
        });
    if let Some(conflict) = passthrough_conflict {
        return Err(PluginError::config(format!(
            "path {conflict} is registered as both anonymous and passthrough"
        )));
    }
    let host_conflict = registry
        .host_passthrough_prefixes
        .iter()
        .chain(&registry.host_passthrough_exact)
        .find(|(host, path)| {
            registry
                .host_prefixes
                .contains(&(host.clone(), path.clone()))
                || registry.host_exact.contains(&(host.clone(), path.clone()))
                || registry
                    .host_method_exact
                    .iter()
                    .any(|(h, _, p)| h == host && p == path)
        });
    if let Some((host, path)) = host_conflict {
        return Err(PluginError::config(format!(
            "path {path} on host {host} is registered as both anonymous and passthrough"
        )));
    }
    Ok(())
}

pub(crate) fn normalize_host_scope(raw: &str) -> PluginResult<String> {
    if raw.is_empty()
        || raw
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        || raw.contains("://")
        || raw.contains('/')
        || raw.contains('\\')
        || raw.contains('*')
        || raw.contains('@')
    {
        return Err(PluginError::config(format!(
            "anonymous path host {raw:?} must be a bare host name without scheme, port, path, or wildcards"
        )));
    }
    if let Ok(addr) = raw.parse::<Ipv6Addr>() {
        return Ok(format!("[{addr}]"));
    }
    if !raw.starts_with('[') && (raw.contains(':') || raw.ends_with('.')) {
        return Err(PluginError::config(format!(
            "anonymous path host {raw:?} must be a bare host name without port or trailing dot"
        )));
    }
    parse_authority(raw)
        .ok()
        .filter(|(_, port)| port.is_none())
        .map(|(host, _)| host)
        .ok_or_else(|| {
            PluginError::config(format!(
                "anonymous path host {raw:?} is not a valid host name"
            ))
        })
}
