use super::PathAuthMode;
use crate::auth::layer::AnonymousRule;
use crate::auth::layer::anonymous::normalize_host_scope;
use kxed_core::PathPrefixTable;
use kxed_core::http::Method;
use std::collections::{BTreeSet, HashMap};

pub(super) struct CompiledRules<'a> {
    pub(super) plugin_prefixes: Vec<(&'a str, PathAuthMode)>,
    pub(super) exact: BTreeSet<Box<str>>,
    pub(super) method_exact: BTreeSet<(Box<str>, Box<str>)>,
    pub(super) passthrough_exact: BTreeSet<Box<str>>,
    pub(super) passthrough_method_exact: BTreeSet<(Box<str>, Box<str>)>,
    pub(super) host_rules: HashMap<String, HostPathRules>,
}

#[derive(Default)]
struct HostRulesBuilder<'a> {
    prefixes: Vec<(&'a str, PathAuthMode)>,
    exact: BTreeSet<Box<str>>,
    method_exact: BTreeSet<(Box<str>, Box<str>)>,
    passthrough_exact: BTreeSet<Box<str>>,
    passthrough_method_exact: BTreeSet<(Box<str>, Box<str>)>,
}

pub(super) struct HostPathRules {
    prefixes: PathPrefixTable<PathAuthMode>,
    exact: BTreeSet<Box<str>>,
    method_exact: BTreeSet<(Box<str>, Box<str>)>,
    passthrough_exact: BTreeSet<Box<str>>,
    passthrough_method_exact: BTreeSet<(Box<str>, Box<str>)>,
}

impl HostPathRules {
    pub(super) fn match_exact_or_prefix(
        &self,
        method: Option<&Method>,
        wire_path: &str,
        canonical_path: &str,
    ) -> Option<PathAuthMode> {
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
        self.prefixes
            .get_matched(canonical_path)
            .map(|(prefix, &mode)| {
                if kxed_core::matches_path_prefix(wire_path, prefix) {
                    mode
                } else {
                    PathAuthMode::Required
                }
            })
    }
}

pub(super) fn compile_registered<'a>(registered: &[AnonymousRule<'a>]) -> CompiledRules<'a> {
    let mut plugin_prefixes = Vec::new();
    let mut exact = BTreeSet::new();
    let mut method_exact = BTreeSet::new();
    let mut passthrough_exact = BTreeSet::new();
    let mut passthrough_method_exact = BTreeSet::new();
    let mut host_builders: HashMap<String, HostRulesBuilder<'a>> = HashMap::new();
    for rule in registered {
        match *rule {
            AnonymousRule::Prefix(prefix) => {
                plugin_prefixes.push((prefix, PathAuthMode::Anonymous));
            }
            AnonymousRule::PassthroughPrefix(prefix) => {
                plugin_prefixes.push((prefix, PathAuthMode::Passthrough));
            }
            AnonymousRule::Exact(path) => {
                exact.insert(Box::from(path));
            }
            AnonymousRule::MethodExact(method, path) => {
                method_exact.insert((Box::from(method), Box::from(path)));
            }
            AnonymousRule::PassthroughExact(path) => {
                passthrough_exact.insert(Box::from(path));
            }
            AnonymousRule::PassthroughMethodExact(method, path) => {
                passthrough_method_exact.insert((Box::from(method), Box::from(path)));
            }
            AnonymousRule::HostPrefix { host, prefix } => {
                host_slot(&mut host_builders, host)
                    .prefixes
                    .push((prefix, PathAuthMode::Anonymous));
            }
            AnonymousRule::HostExact { host, path } => {
                host_slot(&mut host_builders, host)
                    .exact
                    .insert(Box::from(path));
            }
            AnonymousRule::HostMethodExact { host, method, path } => {
                host_slot(&mut host_builders, host)
                    .method_exact
                    .insert((Box::from(method), Box::from(path)));
            }
            AnonymousRule::HostPassthroughPrefix { host, prefix } => {
                host_slot(&mut host_builders, host)
                    .prefixes
                    .push((prefix, PathAuthMode::Passthrough));
            }
            AnonymousRule::HostPassthroughExact { host, path } => {
                host_slot(&mut host_builders, host)
                    .passthrough_exact
                    .insert(Box::from(path));
            }
            AnonymousRule::HostPassthroughMethodExact { host, method, path } => {
                host_slot(&mut host_builders, host)
                    .passthrough_method_exact
                    .insert((Box::from(method), Box::from(path)));
            }
        }
    }
    let host_rules = host_builders
        .into_iter()
        .map(|(host, builder)| {
            (
                host,
                HostPathRules {
                    prefixes: PathPrefixTable::new(builder.prefixes),
                    exact: builder.exact,
                    method_exact: builder.method_exact,
                    passthrough_exact: builder.passthrough_exact,
                    passthrough_method_exact: builder.passthrough_method_exact,
                },
            )
        })
        .collect();
    CompiledRules {
        plugin_prefixes,
        exact,
        method_exact,
        passthrough_exact,
        passthrough_method_exact,
        host_rules,
    }
}

fn host_slot<'a, 'b>(
    builders: &'b mut HashMap<String, HostRulesBuilder<'a>>,
    raw: &str,
) -> &'b mut HostRulesBuilder<'a> {
    let key = normalize_host_scope(raw).unwrap_or_else(|_| raw.to_ascii_lowercase());
    builders.entry(key).or_default()
}

pub(super) fn match_exact_sets(
    passthrough_exact: &BTreeSet<Box<str>>,
    passthrough_method_exact: &BTreeSet<(Box<str>, Box<str>)>,
    exact: &BTreeSet<Box<str>>,
    method_exact: &BTreeSet<(Box<str>, Box<str>)>,
    method: Option<&Method>,
    wire_path: &str,
    canonical_path: &str,
) -> Option<PathAuthMode> {
    if passthrough_exact.contains(canonical_path) {
        return Some(if passthrough_exact.contains(wire_path) {
            PathAuthMode::Passthrough
        } else {
            PathAuthMode::Required
        });
    }
    let resolved_method = method.unwrap_or(&Method::GET);
    if let Some(mode) = match_method_set(
        passthrough_method_exact,
        PathAuthMode::Passthrough,
        resolved_method,
        wire_path,
        canonical_path,
    ) {
        return Some(mode);
    }
    if exact.contains(canonical_path) {
        return Some(if exact.contains(wire_path) {
            PathAuthMode::Anonymous
        } else {
            PathAuthMode::Required
        });
    }
    match_method_set(
        method_exact,
        PathAuthMode::Anonymous,
        resolved_method,
        wire_path,
        canonical_path,
    )
}

fn match_method_set(
    rules: &BTreeSet<(Box<str>, Box<str>)>,
    matched_mode: PathAuthMode,
    method: &Method,
    wire_path: &str,
    canonical_path: &str,
) -> Option<PathAuthMode> {
    let method = method.as_str();
    let has_canonical = rules
        .iter()
        .any(|(m, p)| m.as_ref() == method && p.as_ref() == canonical_path);
    if !has_canonical {
        return None;
    }
    let has_wire = rules
        .iter()
        .any(|(m, p)| m.as_ref() == method && p.as_ref() == wire_path);
    Some(if has_wire {
        matched_mode
    } else {
        PathAuthMode::Required
    })
}
