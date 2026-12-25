use super::*;
use crate::plugin::AppState;
use crate::{AppCtx, AppErr, GuardName, Identity, RequestContext, StatusCode};
use std::collections::BTreeMap;
use std::sync::Arc;

struct AdminUser(i64);

impl AccessPrincipal for AdminUser {
    const ENTITY_TYPE: &'static str = "AdminUser";
    const GROUPS: &'static [&'static str] = &["Role", "Group"];

    fn principal_id(&self) -> String {
        self.0.to_string()
    }
}

struct RecordResource {
    id: i64,
    tenant_id: i64,
    visibility: String,
}

impl AccessResource for RecordResource {
    const ENTITY_TYPE: &'static str = "Record";
    const TABLE_NAME: Option<&'static str> = Some("records");

    fn resource_id(&self) -> String {
        self.id.to_string()
    }

    fn resource_attrs(&self) -> BTreeMap<String, AttrValue> {
        BTreeMap::from([
            ("tenant_id".to_owned(), AttrValue::Int(self.tenant_id)),
            (
                "visibility".to_owned(),
                AttrValue::String(self.visibility.clone()),
            ),
        ])
    }

    fn column_mappings() -> Vec<ColumnMapping> {
        vec![
            ColumnMapping::new("tenant_id", "tenant_id", AttrType::Long, false),
            ColumnMapping::new("visibility", "visibility", AttrType::String, false),
        ]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RecordAction {
    List,
    Delete,
}

impl ActionSet for RecordAction {
    const NAMESPACE: &'static str = "Record";
    const RESOURCE_TYPE: Option<&'static str> = Some("Record");

    fn action_meta(self) -> ActionMeta {
        match self {
            Self::List => Self::all_actions()[0],
            Self::Delete => Self::all_actions()[1],
        }
    }

    fn all_actions() -> &'static [ActionMeta] {
        &[
            ActionMeta {
                id: "Record::List",
                namespace: "Record",
                name: "List",
                resource_type: Some("Record"),
                read: true,
                write: false,
                sensitive: false,
            },
            ActionMeta {
                id: "Record::Delete",
                namespace: "Record",
                name: "Delete",
                resource_type: Some("Record"),
                read: false,
                write: true,
                sensitive: true,
            },
        ]
    }
}

struct StubAuthorizer {
    allow_delete: bool,
    inject_eval_error: bool,
}

impl Authorizer for StubAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            if self.inject_eval_error {
                return Ok(AuthzDecision {
                    allowed: true,
                    matched_policies: vec!["permit-all".to_owned()],
                    errors: vec!["forbid policy attr missing".to_owned()],
                    deny_reason: None,
                    duration_us: 12,
                });
            }
            if request.context.is_restricted_token
                && !request.context.token_abilities.contains(&request.action)
            {
                return Ok(AuthzDecision::deny(
                    vec!["builtin-forbid-restricted-token-out-of-scope".to_owned()],
                    DenyReason::RestrictedTokenOutOfScope,
                    10,
                ));
            }
            if request.action == "Record::Delete" && !self.allow_delete {
                return Ok(AuthzDecision::deny(
                    vec![],
                    DenyReason::NoMatchingPermit,
                    15,
                ));
            }
            Ok(AuthzDecision::allow(vec!["allow-rule".to_owned()], 8))
        })
    }

    fn plan_filter<'a>(
        &'a self,
        request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async move {
            let Some(tenant) = request.context.tenant.as_deref() else {
                return Ok(FilterPlan::DenyAll);
            };
            let tenant_id = tenant.parse::<i64>().unwrap_or(0);
            Ok(FilterPlan::from_expr(FilterExpr::eq(
                "tenant_id",
                tenant_id,
            )))
        })
    }
}

#[test]
fn entity_uid_and_system_call_validate_inputs() {
    let uid = EntityUid::new("App::AdminUser", "42").unwrap();
    assert_eq!(uid.to_string(), "App::AdminUser::\"42\"");
    assert!(EntityUid::new("1Invalid", "1").is_err());
    assert!(EntityUid::new("Admin::", "1").is_err());
    assert!(EntityUid::new("AdminUser", "").is_err());

    let sys = SystemCall::new("billing_reconcile", "nightly ledger sync").unwrap();
    assert_eq!(sys.principal_uid().entity_type(), "System");
    assert_eq!(sys.principal_uid().id(), "billing_reconcile");
    assert_eq!(sys.to_actor().entity_type(), "System");
    assert_eq!(sys.to_actor().entity_id(), Some("billing_reconcile"));
    assert!(SystemCall::new("bad name", "reason").is_err());
    assert!(SystemCall::new("ok", "   ").is_err());
}

#[test]
fn filter_expr_simplifies_boolean_constants_and_empty_sets() {
    let empty_in = FilterExpr::in_values::<_, i64>("id", []);
    assert_eq!(empty_in, FilterExpr::Const(false));

    let folded = FilterExpr::and([
        FilterExpr::eq("tenant_id", 7),
        FilterExpr::Const(true),
        FilterExpr::In {
            column: "status".to_owned(),
            values: vec![],
        },
    ]);
    assert_eq!(FilterPlan::from_expr(folded), FilterPlan::DenyAll);

    let or_true = FilterExpr::or([
        FilterExpr::eq("tenant_id", 7),
        FilterExpr::negate(FilterExpr::Const(false)),
    ]);
    assert_eq!(FilterPlan::from_expr(or_true), FilterPlan::AllowAll);

    let double_neg = FilterExpr::negate(FilterExpr::negate(FilterExpr::is_not_null("owner_id")));
    assert_eq!(
        FilterPlan::from_expr(double_neg),
        FilterPlan::Filter(FilterExpr::is_not_null("owner_id"))
    );
}

#[test]
fn schema_registry_collects_and_detects_conflicts() {
    let mut registry = SchemaRegistry::new();
    registry.register_principal::<AdminUser>().unwrap();
    registry.register_resource::<RecordResource>().unwrap();
    registry.register_action_set::<RecordAction>().unwrap();

    // 重复注册完全一致的定义是幂等的
    registry.register_principal::<AdminUser>().unwrap();
    assert_eq!(registry.entities().count(), 2);
    assert_eq!(registry.actions().count(), 2);
    assert_eq!(
        registry.entity("Record").unwrap().table.as_deref(),
        Some("records")
    );
    assert!(registry.action("Record::Delete").unwrap().sensitive);

    // 冲突定义必须失败
    let conflict = EntityTypeSchema::new("AdminUser").with_member_of(["OtherGroup"]);
    assert!(matches!(
        registry.register_entity(conflict),
        Err(AuthzError::Schema(_))
    ));

    let public = RouteAuthDecl::public("health_probe").unwrap();
    assert!(public.is_public());
    assert!(RouteAuthDecl::public("   ").is_err());
    let decl = RouteAuthDecl::action(RecordAction::List);
    assert_eq!(decl.action_name(), Some("Record::List"));
}

#[tokio::test]
async fn app_ctx_auth_handle_enforces_fail_closed_and_filters() {
    let state = AppState::default();
    let authorizer: Arc<dyn Authorizer> = Arc::new(StubAuthorizer {
        allow_delete: false,
        inject_eval_error: false,
    });
    state.insert("test", authorizer).unwrap();

    let request = RequestContext::new("req-1", state);
    request
        .set_principal(AdminUser(7).principal_uid().unwrap())
        .unwrap();
    request
        .set_auth_context(
            AuthContext::new()
                .with_tenant("99")
                .with_recent_auth(RecentAuth::verified(30, "totp")),
        )
        .unwrap();
    let ctx = AppCtx::with_request(request);
    let record = RecordResource {
        id: 101,
        tenant_id: 99,
        visibility: "team".to_owned(),
    };

    let allowed = ctx
        .auth()
        .authorize(RecordAction::List, &record)
        .await
        .unwrap();
    assert!(allowed.is_allowed());

    let denied = ctx
        .auth()
        .authorize(RecordAction::Delete, &record)
        .await
        .unwrap_err();
    assert_eq!(denied, AppErr::forbidden());

    let inspected = ctx
        .auth()
        .inspect(RecordAction::Delete, &record)
        .await
        .unwrap();
    assert!(!inspected.is_allowed());
    assert_eq!(inspected.reason_code(), "auth.no_matching_permit");

    let plan = ctx
        .auth()
        .plan_filter::<RecordResource, _>(RecordAction::List)
        .await
        .unwrap();
    assert_eq!(plan, FilterPlan::Filter(FilterExpr::eq("tenant_id", 99)));

    // Eval error 即使底层返回 allowed=true 也必须被 fail-closed 拦截
    let err_state = AppState::default();
    let err_authorizer: Arc<dyn Authorizer> = Arc::new(StubAuthorizer {
        allow_delete: true,
        inject_eval_error: true,
    });
    err_state.insert("test", err_authorizer).unwrap();
    let err_req = RequestContext::new("req-2", err_state);
    err_req
        .set_principal(AdminUser(7).principal_uid().unwrap())
        .unwrap();
    let err_ctx = AppCtx::with_request(err_req);
    let eval_report = err_ctx
        .auth()
        .inspect(RecordAction::List, &record)
        .await
        .unwrap();
    assert!(!eval_report.is_allowed());
    assert_eq!(eval_report.reason_code(), "auth.eval_error");
    assert_eq!(
        err_ctx
            .auth()
            .authorize(RecordAction::List, &record)
            .await
            .unwrap_err(),
        AppErr::forbidden()
    );
}

#[tokio::test]
async fn request_context_derives_auth_context_from_identity_when_not_explicitly_set() {
    let state = AppState::default();
    let authorizer: Arc<dyn Authorizer> = Arc::new(StubAuthorizer {
        allow_delete: true,
        inject_eval_error: false,
    });
    state.insert("test", authorizer).unwrap();
    let request = RequestContext::new("req-3", state);
    let guard = GuardName::new("admin").unwrap();
    let identity = Identity::new(guard, "11", "token")
        .unwrap()
        .with_tenant("5")
        .unwrap()
        .with_abilities(["Record::List"])
        .unwrap();
    request.set_identity(Arc::new(identity)).unwrap();
    let ctx = AppCtx::with_request(request);
    let record = RecordResource {
        id: 1,
        tenant_id: 5,
        visibility: "public".to_owned(),
    };

    assert!(
        ctx.auth()
            .authorize(RecordAction::List, &record)
            .await
            .is_ok()
    );
    let err = ctx
        .auth()
        .authorize(RecordAction::Delete, &record)
        .await
        .unwrap_err();
    assert_eq!(err.status(), StatusCode::FORBIDDEN);
}
