//! 为 kxed 请求图提供按 guard 索引的 domain-aware RBAC 授权。

#![cfg_attr(docsrs, feature(doc_cfg))]

mod config;
mod ctx;
mod engine;
mod layer;
mod metrics;
mod plugin;
mod service;
mod unavailable_log;

pub use config::{
    AuthorizationConfig, GroupingRule, ObjectMatch, PolicyAction, PolicyEffect, PolicyPrincipal,
    PolicyRule,
};
pub use ctx::AppCtxAuthorization;
pub use metrics::{AuthorizationMetrics, AuthorizationOutcome};
pub use plugin::{AuthorizationCapability, AuthorizationPlugin};
pub use service::{AuthorizationError, AuthorizationService};

#[cfg(test)]
mod tests;
