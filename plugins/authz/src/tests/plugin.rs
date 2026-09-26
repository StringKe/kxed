use super::support::{boot, policy, repository, TestAuthentication};
use crate::{AuthorizationError, AuthorizationPlugin, AuthorizationService};
use kxed_core::plugin::{
    HttpStage, Plugin, PluginDependencies, PluginError, PluginFuture, PluginManager, PluginStart,
};
use kxed_core::{ConfigLoader, Identity};
use serde_json::json;

struct ConflictingAuthorization;

impl Plugin for ConflictingAuthorization {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<AuthorizationPlugin>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move { ctx.http_transform(HttpStage::Authorization, |graphs| graphs) })
    }
}

#[tokio::test]
async fn authentication_capability_is_required() {
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository()).unwrap();
    manager.register(AuthorizationPlugin::new()).unwrap();
    assert!(matches!(
        manager.boot().await,
        Err(PluginError::MissingCapability { .. })
    ));
}

#[tokio::test]
async fn lifecycle_provides_the_handler_service_after_authentication() {
    let mut harness = boot(repository()).await;
    assert!(harness
        .manager
        .app_state()
        .require::<AuthorizationService>()
        .is_ok());
    harness.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn direct_service_rejects_non_http_actions_before_enforcement() {
    let mut harness = boot(repository()).await;
    let service = harness
        .manager
        .app_state()
        .require::<AuthorizationService>()
        .unwrap();
    let identity = Identity::new(kxed_core::GuardName::new("user").unwrap(), "alice", "test")
        .unwrap()
        .with_tenant("tenant-a")
        .unwrap();
    assert_eq!(
        service.authorize(&identity, "/direct", "get").await,
        Err(AuthorizationError::InvalidRequest)
    );
    assert_eq!(
        service.authorize(&identity, "/direct", "*").await,
        Err(AuthorizationError::InvalidRequest)
    );
    harness.manager.shutdown().await.unwrap();
}

async fn boot_error(path: &str, rules: serde_json::Value) -> String {
    let repository = ConfigLoader::testing()
        .with_override(path, rules)
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(TestAuthentication).unwrap();
    manager.register(AuthorizationPlugin::new()).unwrap();
    manager.boot().await.unwrap_err().to_string()
}

/// 省略 guard 与显式写默认 guard 是同一个 guard，duplicate 与 conflict 要按解析后的 guard 判定。
#[tokio::test]
async fn rules_are_compared_after_resolving_the_default_guard() {
    let implicit = policy("identity", "alice", "t", "/x", "exact", "GET", "allow");
    let mut explicit = policy("identity", "alice", "t", "/x", "exact", "GET", "deny");
    explicit["guard"] = json!("user");
    let error = boot_error("authorization.policies", json!([implicit, explicit])).await;
    assert!(
        error.contains("policies contain conflicting effects"),
        "{error}"
    );

    let implicit = json!({"subject": "alice", "role": "admin", "domain": "t"});
    let mut explicit = implicit.clone();
    explicit["guard"] = json!("user");
    let error = boot_error("authorization.grouping", json!([implicit, explicit])).await;
    assert!(
        error.contains("grouping rules contain a duplicate"),
        "{error}"
    );
}

/// 没有 policy 的 guard 不编译 enforcer，它的 grouping 不会生效，启动时拒绝。
#[tokio::test]
async fn grouping_for_a_guard_without_policies_fails_startup() {
    let grouping = json!([{"guard": "ops", "subject": "alice", "role": "admin", "domain": "t"}]);
    let error = boot_error("authorization.grouping", grouping).await;
    assert!(
        error.contains("grouping names guard ops without policies"),
        "{error}"
    );
}

#[tokio::test]
async fn authorization_owns_the_singleton_pipeline_stage() {
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository()).unwrap();
    manager.register(TestAuthentication).unwrap();
    manager.register(AuthorizationPlugin::new()).unwrap();
    manager.register(ConflictingAuthorization).unwrap();
    let error = manager.boot().await.unwrap_err().to_string();
    assert!(error.contains("HTTP stage Authorization"));
}
