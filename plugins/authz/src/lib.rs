//! 按 guard 隔离的多域 RBAC 路由与动作授权插件。

#![cfg_attr(docsrs, feature(doc_cfg))]

mod config;
mod ctx;
mod engine;
mod layer;
mod metrics;
mod plugin;
mod service;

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
