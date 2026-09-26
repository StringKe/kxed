//! 为 kxed 请求图提供带缓存的 domain-aware RBAC 授权。

mod config;
mod layer;
mod model;
mod path;
mod plugin;
mod service;

pub use config::{
    AuthorizationConfig, GroupingRule, ObjectMatch, PolicyAction, PolicyEffect, PolicyPrincipal,
    PolicyRule,
};
pub use plugin::{AuthorizationCapability, AuthorizationPlugin};
pub use service::{AuthorizationError, AuthorizationService};

#[cfg(test)]
mod tests;
