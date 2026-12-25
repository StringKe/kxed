#![cfg(feature = "livecell-fly")]

use kxed::plugins::livecell::fly::sdui::{TableQuery, Viewer};
use kxed::plugins::livecell::fly::{
    ActionTarget, ResourceContract, ResourceError, ResourceErrorKind,
};
use kxed::plugins::livecell::{
    CronAdmin, CronSchedulePageView, CronScheduleView, CronSchedulesResource,
};
use kxed::prelude::*;
use kxed::testing::TestApp;
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest, PrincipalUid,
};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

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
    paused: AtomicBool,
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
                    paused: self.paused.load(Ordering::SeqCst),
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

    fn pause<'a>(
        &'a self,
        _id: &'a str,
    ) -> kxed::plugins::livecell::ComponentFuture<'a, Result<(), ResourceError>> {
        Box::pin(async move {
            self.paused.store(true, Ordering::SeqCst);
            Ok(())
        })
    }

    fn resume<'a>(
        &'a self,
        _id: &'a str,
    ) -> kxed::plugins::livecell::ComponentFuture<'a, Result<(), ResourceError>> {
        Box::pin(async move {
            self.paused.store(false, Ordering::SeqCst);
            Ok(())
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Phase2aCronProbe;

#[task(max_input = 64)]
impl NormalTask for Phase2aCronProbe {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[tokio::test]
async fn p1_7_cron_schedules_resource_lists_and_triggers_for_operators() {
    let triggers = Arc::new(AtomicUsize::new(0));
    let admin: Arc<dyn CronAdmin> = Arc::new(FakeCronAdmin {
        triggers: triggers.clone(),
        paused: AtomicBool::new(false),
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn p2_task_queue_admin_pauses_and_resumes_cron_schedules_via_resource() {
    let app = TestApp::start(App::new().config(kxed::testing::config()))
        .await
        .expect("start");
    let schedule = app
        .app()
        .schedule_cron("0 0 0 1 1 * 2099", Phase2aCronProbe)
        .await
        .expect("schedule cron");
    let schedule_id = schedule.id().to_string();
    let admin = (*app
        .app()
        .state::<Arc<dyn CronAdmin>>()
        .expect("published cron admin"))
    .clone();
    let resource = CronSchedulesResource::new(admin.clone());

    let authorizer: Arc<dyn Authorizer> = Arc::new(AliceCronAuthorizer);
    let op = Viewer::authenticated("alice")
        .with_tenant("t1")
        .with_principal(PrincipalUid::new("user", "alice").unwrap())
        .with_authorizer(authorizer);

    let initial = resource.find(&op, &schedule_id).await.unwrap();
    assert_eq!(initial["paused"], json!(false));
    assert!(
        resource
            .authorize_action(&op, "pause", Some(&schedule_id))
            .await
            .unwrap()
    );
    assert!(
        !resource
            .authorize_action(&op, "resume", Some(&schedule_id))
            .await
            .unwrap()
    );

    resource
        .run_action(
            &op,
            "pause",
            &ActionTarget::Record(schedule_id.clone()),
            &Value::Null,
        )
        .await
        .unwrap();
    let paused = resource.find(&op, &schedule_id).await.unwrap();
    assert_eq!(paused["paused"], json!(true));
    assert!(
        !resource
            .authorize_action(&op, "pause", Some(&schedule_id))
            .await
            .unwrap()
    );
    assert!(
        resource
            .authorize_action(&op, "resume", Some(&schedule_id))
            .await
            .unwrap()
    );
    assert_eq!(
        resource
            .run_action(
                &op,
                "pause",
                &ActionTarget::Record(schedule_id.clone()),
                &Value::Null,
            )
            .await
            .unwrap_err()
            .kind(),
        ResourceErrorKind::Conflict
    );

    resource
        .run_action(
            &op,
            "resume",
            &ActionTarget::Record(schedule_id.clone()),
            &Value::Null,
        )
        .await
        .unwrap();
    let resumed = resource.find(&op, &schedule_id).await.unwrap();
    assert_eq!(resumed["paused"], json!(false));

    assert_eq!(
        admin.pause("not-a-schedule").await.unwrap_err().kind(),
        ResourceErrorKind::Invalid
    );
    let unknown_id = kxed::task::CronScheduleId::from_bytes([9; 16]).to_string();
    assert_eq!(
        admin.pause(&unknown_id).await.unwrap_err().kind(),
        ResourceErrorKind::NotFound
    );
    assert_eq!(
        admin.resume(&unknown_id).await.unwrap_err().kind(),
        ResourceErrorKind::NotFound
    );

    app.shutdown().await.expect("shutdown");
}
