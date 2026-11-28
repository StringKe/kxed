use super::support::{config, harness, policy, TestAuthentication};
use crate::authz::{AuthorizationError, AuthorizationPlugin, AuthorizationService};
use kxed_core::plugin::{
    HttpStage, Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun,
};
use kxed_core::testing::{PluginHarness, PluginHarnessError};
use kxed_core::Identity;
use serde_json::json;

struct ConflictingAuthorization;

impl Plugin for ConflictingAuthorization {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<AuthorizationPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.http_transform(HttpStage::Authorization, |graphs| graphs)
    }
}

#[tokio::test]
async fn authentication_capability_is_required() {
    let result = PluginHarness::new()
        .config_override("authorization", config())
        .plugin(AuthorizationPlugin::new())
        .boot()
        .await;
    assert!(matches!(
        result,
        Err(PluginHarnessError::Plugin(
            PluginError::MissingCapability { .. }
        ))
    ));
}

#[tokio::test]
async fn lifecycle_provides_the_handler_service_after_authentication() {
    let mut running = harness(config()).boot().await.unwrap();
    assert!(running.require_state::<AuthorizationService>().is_ok());
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn direct_service_rejects_non_http_actions_before_enforcement() {
    let mut running = harness(config()).boot().await.unwrap();
    let service = running.require_state::<AuthorizationService>().unwrap();
    let identity = Identity::new(kxed_core::GuardName::new("user").unwrap(), "alice", "test")
        .unwrap()
        .with_tenant("tenant-a")
        .unwrap();
    assert_eq!(
        service.allows_path(&identity, "/direct", "get").await,
        Err(AuthorizationError::InvalidRequest)
    );
    assert_eq!(
        service.authorize_path(&identity, "/direct", "*").await,
        Err(AuthorizationError::InvalidRequest)
    );
    running.shutdown().await.unwrap();
}

async fn boot_error(path: &str, rules: serde_json::Value) -> String {
    let result = PluginHarness::new()
        .config_override(path, rules)
        .plugin(AuthorizationPlugin::new())
        .plugin(TestAuthentication)
        .boot()
        .await;
    let Err(error) = result else {
        panic!("{path} must fail startup");
    };
    // 策略编译是预检的同一判定：启动失败与预检同为配置错误。
    assert!(error.is_configuration(), "{error}");
    error.to_string()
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
    let error = boot_error("authorization.grouping", grouping.clone()).await;
    assert!(
        error.contains("grouping names guard ops without policies"),
        "{error}"
    );
    let repository = kxed_core::ConfigLoader::testing()
        .with_override("authorization.grouping", grouping)
        .unwrap()
        .load()
        .unwrap();
    let probe = kxed_core::plugin::ProcessLocalProbe::new(repository, Vec::new());
    let checked = <AuthorizationPlugin as kxed_core::plugin::Plugin>::check_type_config(&probe);
    let error = checked.expect_err("the config check rejects what start rejects");
    assert!(
        error
            .to_string()
            .contains("grouping names guard ops without policies"),
        "{error}"
    );
}

#[tokio::test]
async fn authorization_owns_the_singleton_pipeline_stage() {
    let result = harness(config())
        .plugin(ConflictingAuthorization)
        .boot()
        .await;
    let Err(error) = result else {
        panic!("a second Authorization transform must fail startup");
    };
    assert!(error.to_string().contains("HTTP stage Authorization"));
}
