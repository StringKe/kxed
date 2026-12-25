use super::{every_minute, every_two_seconds, idle_host, listed, probe};
use crate::service_support::{Host, Probe, settings};
use crate::support::DatabaseFixture;
use kxed_runtime::task::{CronHandle, CronSchedule, CronScheduleId, TaskService, TaskSpec};
use std::sync::Arc;

/// 启动对账只取消带 App 标记且未出现在本次声明列表中的命名计划；仅接纳请求的进程跳过对账。
#[tokio::test]
async fn reconciliation_cancels_only_app_plans_that_are_undeclared() {
    let fixture = DatabaseFixture::new().await;
    let idle = idle_host(&fixture, 1).await;
    let kept = idle
        .service
        .declare_app_cron("kept", every_minute(), probe(), 0)
        .await
        .unwrap();
    let dropped = idle
        .service
        .declare_app_cron("dropped", every_minute(), probe(), 0)
        .await
        .unwrap();
    let runtime = idle
        .service
        .declare_cron("runtime", every_minute(), probe())
        .await
        .unwrap();
    let content = idle
        .service
        .schedule_cron(every_minute(), probe())
        .await
        .unwrap();
    let declared = [(Probe::NAME, "kept")];
    assert!(
        idle.service
            .retire_undeclared_app_crons(&declared, 0)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(listed(&idle.service).await.len(), 4);
    idle.service.shutdown().await.unwrap();

    let scheduler = Host::with_settings(Arc::new(fixture.reconnect().await), 2, settings()).await;
    let retired = scheduler
        .service
        .retire_undeclared_app_crons(&declared, 0)
        .await
        .unwrap();
    assert_eq!(retired, vec![dropped.id()]);
    let metrics = scheduler.service.render_metrics();
    assert!(
        metrics.contains("\nkxed_task_cron_reconcile_retire_total 1\n"),
        "{metrics}"
    );
    let schedules = listed(&scheduler.service).await;
    let mut remaining: Vec<_> = schedules.iter().map(|schedule| schedule.id).collect();
    remaining.sort();
    let mut expected = vec![kept.id(), runtime.id(), content.id()];
    expected.sort();
    assert_eq!(remaining, expected);
    let again = scheduler
        .service
        .retire_undeclared_app_crons(&declared, 0)
        .await;
    assert!(again.unwrap().is_empty());
    scheduler.service.shutdown().await.unwrap();
}

/// 滚动发布中低代次进程重启时不改写、不取消高代次声明的计划；高代次移除声明后照常取消。
#[tokio::test]
async fn a_lower_generation_neither_rewrites_nor_retires_higher_generation_app_plans() {
    let fixture = DatabaseFixture::new().await;
    let kept = [(Probe::NAME, "kept")];
    let both = [(Probe::NAME, "kept"), (Probe::NAME, "added")];

    let v1 = scheduler_host(&fixture, 1).await;
    let first = declare_at(&v1, "kept", every_minute(), 1).await;
    v1.service.shutdown().await.unwrap();

    let v2 = scheduler_host(&fixture, 2).await;
    let changed = declare_at(&v2, "kept", every_two_seconds(), 2).await;
    assert_eq!(changed.id(), first.id());
    let added = declare_at(&v2, "added", every_minute(), 2).await;
    let retired = v2.service.retire_undeclared_app_crons(&both, 2).await;
    assert!(retired.unwrap().is_empty());
    let higher = plans(&v2.service).await;
    v2.service.shutdown().await.unwrap();

    let restarted = scheduler_host(&fixture, 3).await;
    let lower = declare_at(&restarted, "kept", every_minute(), 1).await;
    assert_eq!(lower.id(), first.id());
    let retired = restarted
        .service
        .retire_undeclared_app_crons(&kept, 1)
        .await;
    assert!(retired.unwrap().is_empty());
    assert_eq!(
        plans(&restarted.service).await,
        higher,
        "the lower generation leaves higher-generation plans untouched"
    );
    restarted.service.shutdown().await.unwrap();

    let v3 = scheduler_host(&fixture, 4).await;
    declare_at(&v3, "kept", every_two_seconds(), 3).await;
    let retired = v3.service.retire_undeclared_app_crons(&kept, 3).await;
    assert_eq!(retired.unwrap(), vec![added.id()]);
    let remaining = plans(&v3.service).await;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].0, first.id());
    v3.service.shutdown().await.unwrap();
}

async fn scheduler_host(fixture: &DatabaseFixture, host: u32) -> Host {
    Host::with_settings(Arc::new(fixture.reconnect().await), host, settings()).await
}

async fn declare_at(
    host: &Host,
    name: &str,
    schedule: CronSchedule,
    generation: u64,
) -> CronHandle<Probe> {
    host.service
        .declare_app_cron(name, schedule, probe(), generation)
        .await
        .unwrap()
}

/// 计划的 id 与表达式；`next_due` 随扫描推进，不参与比较。
async fn plans(service: &TaskService) -> Vec<(CronScheduleId, String)> {
    listed(service)
        .await
        .into_iter()
        .map(|plan| (plan.id, plan.expression))
        .collect()
}
