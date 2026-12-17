use super::{
    authz, call_effects, run_err, run_record, sample_rows, setup_resource, setup_runtime,
    viewer_named,
};
use kxed_livecell::fly::sdui::Locale;
use kxed_livecell::fly::{ActionTarget, ResourceContract, ResourceErrorKind};
use serde_json::json;

#[tokio::test]
async fn pause_and_resume_enforce_authz_state_flip_and_unknown_id() {
    let (resource, _) = setup_resource(sample_rows());
    let op = viewer_named("alice");
    let guest = viewer_named("bob");

    assert!(!authz(&resource, &guest, "pause", Some("cron-1")).await);
    assert!(!authz(&resource, &op, "pause", None).await);
    assert!(!authz(&resource, &op, "pause", Some("missing")).await);
    assert!(!authz(&resource, &op, "unknown", Some("cron-1")).await);
    assert!(authz(&resource, &op, "pause", Some("cron-1")).await);
    assert!(!authz(&resource, &op, "resume", Some("cron-1")).await);
    assert!(authz(&resource, &op, "resume", Some("cron-2")).await);
    assert!(!authz(&resource, &op, "pause", Some("cron-2")).await);

    assert_eq!(
        run_err(&resource, &guest, "pause", "cron-1").await,
        ResourceErrorKind::Denied
    );
    assert_eq!(
        resource
            .run_action(&op, "pause", &ActionTarget::Page, &json!(null))
            .await
            .unwrap_err()
            .kind(),
        ResourceErrorKind::Invalid
    );
    assert_eq!(
        run_err(&resource, &op, "pause", "missing").await,
        ResourceErrorKind::NotFound
    );
    assert_eq!(
        run_err(&resource, &op, "resume", "cron-1").await,
        ResourceErrorKind::Conflict
    );

    run_record(&resource, &op, "pause", "cron-1").await.unwrap();
    assert!(!authz(&resource, &op, "pause", Some("cron-1")).await);
    assert!(authz(&resource, &op, "resume", Some("cron-1")).await);
    assert_eq!(
        run_err(&resource, &op, "pause", "cron-1").await,
        ResourceErrorKind::Conflict
    );
    run_record(&resource, &op, "resume", "cron-1")
        .await
        .unwrap();
    assert!(authz(&resource, &op, "pause", Some("cron-1")).await);

    let (runtime, viewer, _) = setup_runtime(sample_rows());
    let zh = Locale::parse("zh-CN").unwrap();
    let paused = call_effects(&runtime, &viewer, zh, "$resource.action.pause", "cron-1").await;
    assert!(paused.contains("已暂停定时任务"), "{paused}");
    let resumed = call_effects(
        &runtime,
        &viewer,
        Locale::en(),
        "$resource.action.resume",
        "cron-1",
    )
    .await;
    assert!(resumed.contains("Cron schedule resumed"), "{resumed}");
}
