mod controls;
mod layout;
mod scopes;

use super::super::{
    FeaturesPage, GLOBAL_DISABLE, GLOBAL_ENABLE, GLOBAL_RESET, SCOPE_RESET, SCOPE_SAVE,
    SCOPE_TOGGLE,
};
use crate::seaorm::sea_orm::DatabaseConnection;
use crate::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use crate::seaorm::{MigrationLock, SeaOrmPlugin, audit};
use crate::settings::{
    AppCtxFeatures, FEATURES_TABLE, FeatureMeta, FeatureRollout, ScopeOption, SettingsPlugin,
};
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest, PrincipalUid,
};
use kxed_core::testing::PluginHarness;
use kxed_livecell::fly::sdui::{LiveErrorKind, LivecellRuntime, MountError, Viewer};
use kxed_livecell::{
    ClientKind, ClientMessage, ComponentCall, ComponentUpdate, Effect, MountedPage,
    PROTOCOL_VERSION,
};
use serde_json::{Value, json};
use std::sync::Arc;

struct Migrator;

#[crate::seaorm::sea_orm_migration::async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        let mut list = audit::history_migrations();
        list.extend(SettingsPlugin::migrations());
        list
    }
}

async fn setup() -> (kxed_core::testing::RunningPluginHarness, DatabaseConnection) {
    let harness = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("database.max_connections", 1)
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("test_features_fly")))
        .plugin(
            SettingsPlugin::new()
                .with_feature("billing-v2", FeatureRollout::percent(10))
                .with_feature_meta(
                    "dark-mode",
                    FeatureRollout::none(),
                    FeatureMeta::default().with_custom_scope_input(),
                )
                .with_audit_log(),
        );
    let running = harness.boot().await.unwrap();
    let db = (*running.app().state::<DatabaseConnection>().unwrap()).clone();
    (running, db)
}

struct OpsAuthorizer;

impl Authorizer for OpsAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        let allowed =
            request.principal.id() == "1" && request.context.tenant.as_deref() == Some("ops");
        Box::pin(async move {
            Ok(if allowed {
                AuthzDecision::allow(vec!["ops-features".to_owned()], 0)
            } else {
                AuthzDecision::deny(Vec::new(), DenyReason::NoMatchingPermit, 0)
            })
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async move { Ok(FilterPlan::AllowAll) })
    }
}

fn viewer(subject: &str, tenant: &str) -> Viewer {
    let authorizer: Arc<dyn Authorizer> = Arc::new(OpsAuthorizer);
    Viewer::authenticated(subject)
        .with_guard("web")
        .with_tenant(tenant)
        .with_principal(PrincipalUid::new("user", subject).unwrap())
        .with_authorizer(authorizer)
}

async fn send_commit(
    runtime: &LivecellRuntime,
    mounted: &MountedPage,
    revision: &mut u64,
    viewer: &Viewer,
    updates: Vec<ComponentUpdate>,
    calls: Vec<ComponentCall>,
) -> String {
    let target = calls
        .first()
        .map(|call| call.method.clone())
        .unwrap_or_default();
    let message = ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: mounted.guard.clone(),
        csrf: mounted.csrf.clone(),
        revision: *revision,
        event_id: format!("ev-{}", *revision),
        kind: ClientKind::Event,
        target,
        payload: Value::Object(serde_json::Map::new()),
        updates,
        calls,
        last_applied_seq: None,
    };
    let response = kxed_livecell::with_region_patch_cap(true, runtime.handle(message, viewer))
        .await
        .unwrap();
    *revision = response.revision;
    if let Some(latest) = runtime.test_page_last_html(&response.page).await {
        return latest;
    }
    response
        .effects
        .into_iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html),
            Effect::Patch { frame, .. } => {
                let mut joined = String::new();
                for op in frame.ops {
                    match op {
                        kxed_livecell::PatchOp::FullSync { html }
                        | kxed_livecell::PatchOp::RegionPatch { html, .. }
                        | kxed_livecell::PatchOp::RegionInsert { html, .. } => {
                            joined.push_str(&html);
                        }
                        _ => {}
                    }
                }
                (!joined.is_empty()).then_some(joined)
            }
            _ => None,
        })
        .unwrap_or_default()
}

fn call(method: &str, params: Vec<Value>) -> ComponentCall {
    ComponentCall {
        method: method.to_owned(),
        params,
        metadata: Value::Null,
    }
}
