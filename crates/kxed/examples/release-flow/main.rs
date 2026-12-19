//! 发布流程示例：步骤落库、外部写失败停住、人工续跑从失败步骤开始、单执行者与按目标展开。

use kxed::plugins::seaorm::sea_orm::Database;
use kxed::plugins::state_machine::{
    FlowDefinition, FlowError, FlowSnapshot, RunStatus, SqlStateMachineStore, StateMachineHandle,
    StepCtx, StepDone, StepEffect, StepFailure, StepStatus,
};
use kxed::serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[kxed::tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::connect("sqlite::memory:").await?;
    SqlStateMachineStore::migrate(&db).await?;
    let handle =
        StateMachineHandle::with_sql(SqlStateMachineStore::new(db)?, Duration::from_secs(5));

    let fail_upload = Arc::new(AtomicUsize::new(1));
    let definition = release_definition(Arc::clone(&fail_upload));
    let flow = handle.flow(definition.clone())?;

    flow.create("rel-2026-12-19", json!({ "commit": "3f9c2a1" }))
        .await?;
    println!("== 首次执行：上传外部存储失败，停在该步骤 ==");
    let stopped = flow.run("rel-2026-12-19").await?;
    print_snapshot("run", &stopped);
    assert_eq!(stopped.status, RunStatus::Failed);
    assert_eq!(stopped.steps[1].status, StepStatus::Failed);
    assert_eq!(stopped.steps[1].attempts, 1, "外部写步骤失败不自动重试");

    println!("\n== 未确认前再次 run 被拒绝 ==");
    match flow.run("rel-2026-12-19").await {
        Err(FlowError::NeedsResume { .. }) => println!("NeedsResume：等待人工确认"),
        other => panic!("unexpected {other:?}"),
    }

    println!("\n== 换一个执行者实例从同一数据库读取并续跑（模拟重启） ==");
    let restarted = handle.flow(release_definition(Arc::clone(&fail_upload)))?;
    let resumed = restarted.resume("rel-2026-12-19", "alice").await?;
    print_snapshot("resume", &resumed);
    assert_eq!(resumed.status, RunStatus::Succeeded);
    assert_eq!(resumed.steps[0].attempts, 1, "已成功的步骤不重做");
    assert_eq!(resumed.steps[1].attempts, 2);

    println!("\n== 单执行者：执行中第二个执行者 run 得到 Busy ==");
    // 在同一进程里用另一个 Flow 实例模拟另一个集群实例；真实集群里两个进程绑定同一数据库即可。
    let busy_flow = handle.flow(busy_definition(&handle))?;
    busy_flow
        .create("rel-busy", json!({ "commit": "demo" }))
        .await?;
    let blocked = busy_flow.run("rel-busy").await?;
    assert_eq!(blocked.status, RunStatus::Succeeded);
    assert_eq!(blocked.steps[0].output, json!({ "busy": true }));
    println!("第二个执行者得到 Busy，原执行者独占运行。");

    println!("\n== 审计历史 ==");
    let history = restarted.history("rel-2026-12-19", 10).await?;
    for entry in history {
        println!(
            "v{} {} -> {} ({}) actor={:?}",
            entry.version, entry.from_state, entry.to_state, entry.event, entry.actor
        );
    }
    Ok(())
}

fn release_definition(fail_upload: Arc<AtomicUsize>) -> FlowDefinition {
    FlowDefinition::builder("release")
        .step("snapshot", StepEffect::ReadOnly, |ctx: StepCtx| {
            Box::pin(async move {
                let commit = ctx.input["commit"].as_str().unwrap_or_default();
                let sha = format!("sha256:{commit}");
                Ok(StepDone::new(json!({ "sha": sha })).with_input(json!({ "commit": commit })))
            })
        })
        .step("build", StepEffect::ExternalWrite, move |ctx| {
            let fail_upload = Arc::clone(&fail_upload);
            Box::pin(async move {
                let sha = ctx.output("snapshot").unwrap()["sha"].as_str().unwrap();
                if fail_upload.swap(0, Ordering::SeqCst) == 1 {
                    return Err(StepFailure::new("object store returned 503"));
                }
                Ok(StepDone::new(json!({ "artifact": format!("build-{sha}") })))
            })
        })
        .step("domain", StepEffect::ExternalWrite, |_| {
            Box::pin(
                async move { Ok(StepDone::new(json!({ "dns": "updated", "cert": "issued" }))) },
            )
        })
        .fan_out(
            "deploy",
            |_| Box::pin(async move { Ok(targets()) }),
            |children| {
                children
                    .step("assemble", StepEffect::Idempotent, |ctx| {
                        Box::pin(async move {
                            let target = ctx.target.clone().unwrap_or_default();
                            let artifact =
                                ctx.output("build").unwrap()["artifact"].as_str().unwrap();
                            Ok(StepDone::new(
                                json!({ "bundle": format!("{target}:{artifact}") }),
                            ))
                        })
                    })
                    .step("upload", StepEffect::ExternalWrite, |ctx| {
                        Box::pin(async move {
                            let bundle = ctx.output("assemble").unwrap()["bundle"].clone();
                            Ok(StepDone::new(
                                json!({ "uploaded": bundle, "key": ctx.idempotency_key() }),
                            ))
                        })
                    })
                    .step("switch", StepEffect::ExternalWrite, |ctx| {
                        Box::pin(async move {
                            let target = ctx.target.clone().unwrap_or_default();
                            Ok(StepDone::new(json!({ "switched": target })))
                        })
                    })
            },
        )
        .retry_delay(Duration::from_millis(10))
        .lease(Duration::from_secs(30))
        .build()
        .expect("valid release flow")
}

fn busy_definition(handle: &StateMachineHandle) -> FlowDefinition {
    let probe_handle = handle.clone();
    FlowDefinition::builder("busy-probe")
        .step("probe", StepEffect::ExternalWrite, move |ctx: StepCtx| {
            let handle = probe_handle.clone();
            Box::pin(async move {
                let probe_handle = handle.clone();
                let second = handle
                    .flow(busy_definition(&probe_handle))
                    .map_err(StepFailure::from)?;
                match second.run(&ctx.run_id).await {
                    Err(FlowError::Busy { .. }) => Ok(StepDone::new(json!({ "busy": true }))),
                    Ok(_) => Err(StepFailure::new("second executor was not blocked")),
                    Err(error) => Err(StepFailure::from(error)),
                }
            })
        })
        .build()
        .expect("valid probe flow")
}

fn targets() -> Vec<String> {
    vec!["a.example.test".to_string(), "b.example.test".to_string()]
}

fn print_snapshot(label: &str, snapshot: &FlowSnapshot) {
    println!(
        "[{label}] status={:?} version={} error={:?}",
        snapshot.status, snapshot.version, snapshot.error
    );
    for step in &snapshot.steps {
        let output: &Value = &step.output;
        println!(
            "  {:<32} {:?} attempts={} effect={:?} output={} error={:?}",
            step.id, step.status, step.attempts, step.effect, output, step.error
        );
    }
}
