#![cfg(feature = "livecell-fly")]

use kxed::plugins::livecell::fly::sdui::{TableQuery, Viewer};
use kxed::plugins::livecell::fly::{ActionTarget, ResourceContract, ResourceError};
use kxed::plugins::livecell::{
    CronAdmin, CronSchedulePageView, CronScheduleView, CronSchedulesResource,
};
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest, PrincipalUid,
};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct AliceCronAuthorizer;

impl Authorizer for AliceCronAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            if request.principal.id() == "alice" {
                Ok(AuthzDecision::allow(vec!["alice-cron".to_owned()], 0))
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

struct FakeCronAdmin {
    triggers: Arc<AtomicUsize>,
}

impl CronAdmin for FakeCronAdmin {
    fn schedules<'a>(
        &'a self,
        _task: Option<&'a str>,
        _after: Option<&'a str>,
        _limit: usize,
    ) -> kxed::plugins::livecell::ComponentFuture<'a, Result<CronSchedulePageView, ResourceError>>
    {
        Box::pin(async move {
            Ok(CronSchedulePageView {
                rows: vec![CronScheduleView {
                    id: "cron-1".to_owned(),
                    name: "nightly_cleanup".to_owned(),
                    label: None,
                    description: None,
                    task: "cleanup".to_owned(),
                    expression: "0 0 3 * * *".to_owned(),
                    misfire: "default".to_owned(),
                    overlap: "default".to_owned(),
                    declared: true,
                    next_fire_at: None,
                }],
                next: None,
            })
        })
    }

    fn trigger<'a>(
        &'a self,
        _id: &'a str,
    ) -> kxed::plugins::livecell::ComponentFuture<'a, Result<String, ResourceError>> {
        Box::pin(async move {
            self.triggers.fetch_add(1, Ordering::SeqCst);
            Ok("task-triggered-1".to_owned())
        })
    }
}

#[tokio::test]
async fn p1_7_cron_schedules_resource_lists_and_triggers_for_operators() {
    let triggers = Arc::new(AtomicUsize::new(0));
    let admin: Arc<dyn CronAdmin> = Arc::new(FakeCronAdmin {
        triggers: triggers.clone(),
    });
    let resource = CronSchedulesResource::new(admin);
    let authorizer: Arc<dyn Authorizer> = Arc::new(AliceCronAuthorizer);
    let op = Viewer::authenticated("alice")
        .with_tenant("t1")
        .with_principal(PrincipalUid::new("user", "alice").unwrap())
        .with_authorizer(authorizer.clone());
    let guest = Viewer::authenticated("bob")
        .with_tenant("t1")
        .with_principal(PrincipalUid::new("user", "bob").unwrap())
        .with_authorizer(authorizer);
    assert_eq!(
        resource
            .list(&op, &TableQuery::new())
            .await
            .unwrap()
            .records()
            .len(),
        1
    );
    assert!(resource.list(&guest, &TableQuery::new()).await.is_err());
    resource
        .run_action(
            &op,
            "trigger",
            &ActionTarget::Record("cron-1".to_owned()),
            &Value::Null,
        )
        .await
        .unwrap();
    assert_eq!(triggers.load(Ordering::SeqCst), 1);
}
