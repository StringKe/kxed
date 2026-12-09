//! `ListSpec` 的显式开关：`group`、`after` 游标，以及 `trashed` 与 `parent` 要求对应槽的 permission。

use super::*;
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest, PrincipalUid,
};
use kxed_core::{GuardName, Identity, RequestContext};
use std::sync::Arc;

const MODES: ListSpec = ListSpec::new()
    .sort(&["qty"])
    .group(&["status"])
    .after(&["qty", "id"])
    .with_trashed("seaorm.modes.restore")
    .parent("status", "seaorm.modes.children");

#[kxed_runtime::procedure::mutation(name = "seaorm.modes.restore", permission = "order.restore")]
async fn restore(_ctx: &AppCtx) -> Result<(), kxed_core::AppErr> {
    Ok(())
}

#[kxed_runtime::procedure::query(name = "seaorm.modes.children", permission = "order.children")]
async fn children(_ctx: &AppCtx) -> Result<(), kxed_core::AppErr> {
    Ok(())
}

struct Operator;

/// ann 只能恢复，bob 另有取子行的权限。
impl Authorizer for Operator {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            let allowed = match request.principal.id() {
                "bob" => matches!(request.action.as_str(), "order.restore" | "order.children"),
                _ => request.action == "order.restore",
            };
            if allowed {
                Ok(AuthzDecision::allow(vec!["operator".to_owned()], 0))
            } else {
                Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    0,
                ))
            }
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async move { Ok(FilterPlan::AllowAll) })
    }
}

async fn operator(running: &kxed_core::testing::RunningPluginHarness) -> AppCtx {
    signed_in(running, "ann")
}

fn signed_in(running: &kxed_core::testing::RunningPluginHarness, subject: &str) -> AppCtx {
    let request = RequestContext::new("modes", running.app_state());
    let guard = GuardName::new("user").unwrap();
    request
        .set_identity(Arc::new(Identity::new(guard, subject, "s").unwrap()))
        .unwrap();
    request
        .set_principal(PrincipalUid::new("user", subject).unwrap())
        .unwrap();
    AppCtx::with_request(request)
}

async fn created_with_access() -> (kxed_core::testing::RunningPluginHarness, AppCtx) {
    let authorizer: Arc<dyn Authorizer> = Arc::new(Operator);
    let running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .plugin(crate::seaorm::SeaOrmPlugin::new())
        .state(authorizer)
        .boot()
        .await
        .unwrap();
    seed(&running).await;
    let ctx = operator(&running).await;
    (running, ctx)
}

#[tokio::test]
async fn group_orders_before_sort_and_must_be_listed() {
    let (mut running, ctx) = created_with_access().await;
    let page = ctx
        .list::<order::Entity>(
            &input(serde_json::json!({ "group": "status", "sort": [{ "column": "qty" }] })),
            &MODES,
        )
        .await
        .unwrap();
    let rows: Vec<_> = page
        .data
        .iter()
        .map(|row| (row.status.as_str(), row.qty))
        .collect();
    assert_eq!(rows, [("new", 1), ("new", 3), ("shipped", 2)]);
    let error = ctx
        .list::<order::Entity>(&input(serde_json::json!({ "group": "sku" })), &MODES)
        .await
        .unwrap_err();
    assert_eq!(error.violations()[0].field(), "group");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_after_cursor_walks_every_row_once_in_column_order() {
    let (mut running, ctx) = created_with_access().await;
    let mut seen = Vec::new();
    let mut after = String::new();
    loop {
        let page = ctx
            .list::<order::Entity>(
                &input(serde_json::json!({ "after": after, "per_page": 2 })),
                &MODES,
            )
            .await
            .unwrap();
        seen.extend(page.data.iter().map(|row| row.id));
        let PageMeta::Cursor {
            next_cursor,
            has_more,
            ..
        } = page.meta
        else {
            panic!("an after list pages by cursor");
        };
        assert_eq!(has_more, next_cursor.is_some());
        match next_cursor {
            Some(next) => after = next,
            None => break,
        }
    }
    assert_eq!(seen, [2, 3, 1], "ordered by qty then id");
    let sorted = ctx
        .list::<order::Entity>(
            &input(serde_json::json!({ "after": "", "sort": [{ "column": "qty" }] })),
            &MODES,
        )
        .await
        .unwrap_err();
    assert_eq!(sorted.violations()[0].field(), "after");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn trashed_and_parent_require_the_declared_permission() {
    let (mut running, ctx) = created_with_access().await;
    let db = running.app_state().require::<DatabaseConnection>().unwrap();
    db.execute_unprepared(
        "UPDATE kxed_procedure_orders SET deleted_at = '2026-11-19 00:00:00' WHERE id = 3",
    )
    .await
    .unwrap();
    fn ids(page: &Collection<order::Model>) -> Vec<i64> {
        page.data.iter().map(|row| row.id).collect()
    }
    let live = ctx
        .list::<order::Entity>(
            &input(serde_json::json!({ "sort": [{ "column": "qty" }] })),
            &MODES,
        )
        .await
        .unwrap();
    assert_eq!(
        ids(&live),
        [2, 1],
        "the soft-deleted row is out of the normal list"
    );
    let trashed = ctx
        .list::<order::Entity>(
            &input(serde_json::json!({ "trashed": true, "sort": [{ "column": "qty" }] })),
            &MODES,
        )
        .await
        .unwrap();
    assert_eq!(
        ids(&trashed),
        [2, 3, 1],
        "the restore permission opens the soft-deleted row"
    );
    let nested = signed_in(&running, "bob")
        .list::<order::Entity>(
            &input(serde_json::json!({ "parent": "new", "sort": [{ "column": "qty" }] })),
            &MODES,
        )
        .await
        .unwrap();
    assert_eq!(
        ids(&nested),
        [2, 1],
        "the children permission admits the parent filter"
    );
    let denied = ctx
        .list::<order::Entity>(&input(serde_json::json!({ "parent": "new" })), &MODES)
        .await
        .unwrap_err();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    let anonymous = AppCtx::new(running.app_state());
    let refused = anonymous
        .list::<order::Entity>(&input(serde_json::json!({ "trashed": true })), &MODES)
        .await
        .unwrap_err();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    const MISNAMED: ListSpec = ListSpec::new().with_trashed("seaorm.modes.missing");
    let misnamed = ctx
        .list::<order::Entity>(&input(serde_json::json!({ "trashed": true })), &MISNAMED)
        .await
        .unwrap_err();
    assert_eq!(misnamed.status(), StatusCode::INTERNAL_SERVER_ERROR);
    running.shutdown().await.unwrap();
}
