use super::support::{boot, repository, TestAuthentication};
use crate::{AuthorizationError, AuthorizationPlugin, AuthorizationService};
use kxed_core::plugin::{
    HttpStage, Plugin, PluginDependencies, PluginError, PluginFuture, PluginManager, PluginStart,
};
use kxed_core::Identity;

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
