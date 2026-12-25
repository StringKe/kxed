use super::super::definition::{FlowDefinition, StepFailure};
use super::super::model::{RunStatus, StepEffect, StepStatus};
use super::{LEASE, RETRY_DELAY, TestClock, flow, ok};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[tokio::test]
async fn fan_out_expands_targets_and_resumes_only_the_failed_substep() {
    let clock = TestClock::new();
    let upload_b = Arc::new(AtomicUsize::new(0));
    let ub = Arc::clone(&upload_b);
    let deploy_calls = Arc::new(AtomicUsize::new(0));
    let d = Arc::clone(&deploy_calls);
    let definition = FlowDefinition::builder("site")
        .step("snapshot", StepEffect::ReadOnly, |_| {
            Box::pin(async move { ok(json!({ "sha": "abc" })) })
        })
        .fan_out(
            "deploy",
            move |ctx| {
                let d = Arc::clone(&d);
                Box::pin(async move {
                    d.fetch_add(1, Ordering::SeqCst);
                    let _ = ctx;
                    Ok(vec!["a.example".to_string(), "b.example".to_string()])
                })
            },
            |children| {
                children
                    .step("assemble", StepEffect::Idempotent, |ctx| {
                        Box::pin(async move {
                            let sha = ctx.output("snapshot").unwrap()["sha"].as_str().unwrap();
                            let target = ctx.target.clone().unwrap();
                            ok(json!({ "bundle": format!("{target}-{sha}") }))
                        })
                    })
                    .step("upload", StepEffect::ExternalWrite, move |ctx| {
                        let ub = Arc::clone(&ub);
                        Box::pin(async move {
                            let target = ctx.target.clone().unwrap();
                            let bundle = ctx.output("assemble").unwrap()["bundle"].clone();
                            if target == "b.example" && ub.fetch_add(1, Ordering::SeqCst) == 0 {
                                return Err(StepFailure::new("upload timed out"));
                            }
                            ok(json!({ "uploaded": bundle, "key": ctx.idempotency_key() }))
                        })
                    })
                    .step("switch", StepEffect::ExternalWrite, |ctx| {
                        Box::pin(
                            async move { ok(json!({ "switched": ctx.target.clone().unwrap() })) },
                        )
                    })
            },
        )
        .retry_delay(RETRY_DELAY)
        .lease(LEASE)
        .build()
        .unwrap();
    let flow = flow(definition, &clock);
    flow.create("site-1", json!({})).await.unwrap();

    let stopped = flow.run("site-1").await.unwrap();
    assert_eq!(stopped.status, RunStatus::Failed);
    assert_eq!(stopped.steps.len(), 8);
    let ids: Vec<&str> = stopped.steps.iter().map(|step| step.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "snapshot",
            "deploy",
            "deploy/a.example/assemble",
            "deploy/a.example/upload",
            "deploy/a.example/switch",
            "deploy/b.example/assemble",
            "deploy/b.example/upload",
            "deploy/b.example/switch",
        ]
    );
    assert_eq!(
        stopped.steps[1].output,
        json!({ "targets": ["a.example", "b.example"] })
    );
    assert_eq!(stopped.steps[3].status, StepStatus::Succeeded);
    assert_eq!(stopped.steps[3].output["uploaded"], "a.example-abc");
    assert_eq!(
        stopped.steps[3].output["key"],
        "site-1/deploy/a.example/upload"
    );
    assert_eq!(stopped.steps[5].status, StepStatus::Succeeded);
    assert_eq!(stopped.steps[6].status, StepStatus::Failed);
    assert_eq!(stopped.steps[6].error.as_deref(), Some("upload timed out"));
    assert_eq!(stopped.steps[7].status, StepStatus::Pending);
    assert_eq!(deploy_calls.load(Ordering::SeqCst), 1);

    let resumed = flow.resume("site-1", "alice").await.unwrap();
    assert_eq!(resumed.status, RunStatus::Succeeded);
    assert_eq!(resumed.steps.len(), 8);
    assert_eq!(
        resumed.steps[3].attempts, 1,
        "a.example upload not repeated"
    );
    assert_eq!(resumed.steps[6].attempts, 2);
    assert_eq!(deploy_calls.load(Ordering::SeqCst), 1);
    assert_eq!(upload_b.load(Ordering::SeqCst), 2);
    assert_eq!(resumed.steps[7].status, StepStatus::Succeeded);
    assert_eq!(resumed.steps[7].output, json!({ "switched": "b.example" }));
}

#[tokio::test]
async fn fan_out_rejects_bad_targets_as_step_failure() {
    let clock = TestClock::new();
    let definition = FlowDefinition::builder("bad-target")
        .fan_out(
            "deploy",
            |_| Box::pin(async { Ok(vec!["x/y".to_string()]) }),
            |children| {
                children.step("upload", StepEffect::ExternalWrite, |_| {
                    Box::pin(async { ok(json!({})) })
                })
            },
        )
        .max_attempts(1)
        .retry_delay(RETRY_DELAY)
        .lease(LEASE)
        .build()
        .unwrap();
    let flow = flow(definition, &clock);
    flow.create("bad-1", json!({})).await.unwrap();
    let snapshot = flow.run("bad-1").await.unwrap();
    assert_eq!(snapshot.status, RunStatus::Failed);
    assert_eq!(snapshot.steps.len(), 1);
    assert!(snapshot.error.unwrap().contains("without `/`"));
}
