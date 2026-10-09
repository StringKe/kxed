use super::cron_service::every_second;
use super::service_support::{options, settings, Host, Probe};
use super::support::DatabaseFixture;
use kxed_task::{
    CronCancelOutcome, CronHandle, CronSchedule, CronScheduleError, CronScheduleId,
    CronScheduleInfo, TaskService, TaskSpec, MAX_CRON_NAME_BYTES,
};
use std::sync::Arc;
use std::time::Duration;

fn every_minute() -> CronSchedule {
    CronSchedule::parse("0 * * * * * *").unwrap()
}

fn probe() -> Probe {
    Probe {
        wait: false,
        failures: 0,
    }
}

fn every_two_seconds() -> CronSchedule {
    CronSchedule::parse("*/2 * * * * *").unwrap()
}

async fn listed(service: &TaskService) -> Vec<CronScheduleInfo> {
    service.cron_schedules::<Probe>(None, 256).await.unwrap()
}

async fn idle_host(fixture: &DatabaseFixture, host: u32) -> Host {
    let mut idle = settings();
    idle.scheduling_enabled = false;
    Host::with_settings(Arc::new(fixture.reconnect().await), host, idle).await
}

#[tokio::test]
async fn a_changed_declaration_replaces_the_plan_with_the_same_name() {
    let fixture = DatabaseFixture::new().await;
    let host = idle_host(&fixture, 1).await;
    let first = host
        .service
        .declare_cron("probe", probe(), every_second(), options())
        .await
        .unwrap();
    let repeated = host
        .service
        .declare_cron("probe", probe(), every_second(), options())
        .await
        .unwrap();
    assert_eq!(repeated.id(), first.id());
    let before = listed(&host.service).await;
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].id, first.id());
    assert_eq!(before[0].name.as_deref(), Some("probe"));
    assert!(before[0].next_due.is_some());

    let changed = host
        .service
        .declare_cron(
            "probe",
            probe(),
            every_two_seconds(),
            options().with_timeout(Duration::from_secs(5)),
        )
        .await
        .unwrap();
    assert_eq!(changed.id(), first.id());
    let after = listed(&host.service).await;
    assert_eq!(
        after.len(),
        1,
        "the old plan must not keep firing beside the new one"
    );
    assert_eq!(after[0].id, first.id());
    assert_ne!(after[0].expression, before[0].expression);
    assert_eq!(first.cancel().await.unwrap(), CronCancelOutcome::Superseded);
    assert_eq!(listed(&host.service).await, after);
    host.service.shutdown().await.unwrap();

    let restarted = idle_host(&fixture, 2).await;
    let redeclared = restarted
        .service
        .declare_cron("probe", probe(), every_second(), options())
        .await
        .unwrap();
    assert_eq!(redeclared.id(), first.id());
    let reverted = listed(&restarted.service).await;
    assert_eq!(reverted.len(), 1);
    assert_eq!(reverted[0].expression, before[0].expression);
    assert_eq!(
        redeclared.cancel().await.unwrap(),
        CronCancelOutcome::Cancelled
    );
    assert!(listed(&restarted.service).await.is_empty());

    let rebuilt = restarted
        .service
        .declare_cron("probe", probe(), every_second(), options())
        .await
        .unwrap();
    assert_eq!(
        rebuilt.id(),
        first.id(),
        "a cancelled named plan is rebuilt on its own id"
    );
    assert_eq!(listed(&restarted.service).await.len(), 1);
    assert_eq!(
        redeclared.cancel().await.unwrap(),
        CronCancelOutcome::Superseded,
        "the rebuilt plan is a new incarnation, so the cancelled handle no longer controls it"
    );
    assert_eq!(
        rebuilt.cancel().await.unwrap(),
        CronCancelOutcome::Cancelled
    );
    restarted.service.shutdown().await.unwrap();
}

/// 升级后 `App::cron` 首次带上 App 标记重新声明：换一代，但游标不变，停机期间的积压照常补跑。
#[tokio::test]
async fn adding_the_app_marker_keeps_the_cursor() {
    let fixture = DatabaseFixture::new().await;
    let host = idle_host(&fixture, 1).await;
    let unmarked = host
        .service
        .declare_cron("probe", probe(), every_minute(), options())
        .await
        .unwrap();
    let before = listed(&host.service).await;
    let marked = host
        .service
        .declare_app_cron("probe", probe(), every_minute(), options(), 0)
        .await
        .unwrap();
    assert_eq!(marked.id(), unmarked.id());
    let after = listed(&host.service).await;
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].next_due, before[0].next_due);
    assert_eq!(
        unmarked.cancel().await.unwrap(),
        CronCancelOutcome::Superseded
    );
    assert_eq!(marked.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    host.service.shutdown().await.unwrap();
}

/// 启动对账只取消带 App 标记、这次不再声明的命名计划；只接纳请求的进程不对账。
#[tokio::test]
async fn reconciliation_cancels_only_app_plans_that_are_no_longer_declared() {
    let fixture = DatabaseFixture::new().await;
    let idle = idle_host(&fixture, 1).await;
    let kept = idle
        .service
        .declare_app_cron("kept", probe(), every_minute(), options(), 0)
        .await
        .unwrap();
    let dropped = idle
        .service
        .declare_app_cron("dropped", probe(), every_minute(), options(), 0)
        .await
        .unwrap();
    let runtime = idle
        .service
        .declare_cron("runtime", probe(), every_minute(), options())
        .await
        .unwrap();
    let content = idle
        .service
        .schedule_cron(probe(), every_minute(), options())
        .await
        .unwrap();
    let declared = [(Probe::IDENTITY, "kept")];
    assert!(idle
        .service
        .retire_undeclared_app_crons(&declared, 0)
        .await
        .unwrap()
        .is_empty());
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
        metrics.contains("\nkxed_task_cron_reconcile_retired_total 1\n"),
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

/// 滚动发布中旧代次的进程重启：不改写、不取消更高代次声明的计划；更高代次删掉声明后照常取消。
#[tokio::test]
async fn an_older_generation_neither_rewrites_nor_retires_newer_app_plans() {
    let fixture = DatabaseFixture::new().await;
    let kept = [(Probe::IDENTITY, "kept")];
    let both = [(Probe::IDENTITY, "kept"), (Probe::IDENTITY, "added")];

    let v1 = scheduler_host(&fixture, 1).await;
    let first = declare_at(&v1, "kept", every_minute(), 1).await;
    v1.service.shutdown().await.unwrap();

    let v2 = scheduler_host(&fixture, 2).await;
    let changed = declare_at(&v2, "kept", every_two_seconds(), 2).await;
    assert_eq!(changed.id(), first.id());
    let added = declare_at(&v2, "added", every_minute(), 2).await;
    let retired = v2.service.retire_undeclared_app_crons(&both, 2).await;
    assert!(retired.unwrap().is_empty());
    let newer = plans(&v2.service).await;
    v2.service.shutdown().await.unwrap();

    let restarted = scheduler_host(&fixture, 3).await;
    let old = declare_at(&restarted, "kept", every_minute(), 1).await;
    assert_eq!(old.id(), first.id());
    let retired = restarted
        .service
        .retire_undeclared_app_crons(&kept, 1)
        .await;
    assert!(retired.unwrap().is_empty());
    assert_eq!(
        plans(&restarted.service).await,
        newer,
        "the older generation leaves the newer plans as they are"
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
    let service = &host.service;
    service
        .declare_app_cron(name, probe(), schedule, options(), generation)
        .await
        .unwrap()
}

/// 计划的 id 与表达式；`next_due` 随扫描推进，不参与比较。
async fn plans(service: &TaskService) -> Vec<(CronScheduleId, String)> {
    let listed = listed(service).await.into_iter();
    listed.map(|plan| (plan.id, plan.expression)).collect()
}

#[tokio::test]
async fn named_plans_coexist_with_other_names_and_unnamed_schedules() {
    let fixture = DatabaseFixture::new().await;
    let host = idle_host(&fixture, 1).await;
    let nightly = host
        .service
        .declare_cron("nightly", probe(), every_second(), options())
        .await
        .unwrap();
    let hourly = host
        .service
        .declare_cron("hourly", probe(), every_second(), options())
        .await
        .unwrap();
    let unnamed = host
        .service
        .schedule_cron(probe(), every_second(), options())
        .await
        .unwrap();
    assert_ne!(nightly.id(), hourly.id());
    assert_ne!(nightly.id(), unnamed.id());
    let all = listed(&host.service).await;
    let mut ids: Vec<_> = all.iter().map(|schedule| schedule.id).collect();
    let mut expected = vec![nightly.id(), hourly.id(), unnamed.id()];
    expected.sort();
    assert_eq!(ids, expected, "listing is ordered by id");
    let unnamed_row = all
        .iter()
        .find(|schedule| schedule.id == unnamed.id())
        .unwrap();
    assert_eq!(unnamed_row.name, None);

    let first_page = host.service.cron_schedules::<Probe>(None, 2).await.unwrap();
    let rest = host
        .service
        .cron_schedules::<Probe>(Some(first_page[1].id), 2)
        .await
        .unwrap();
    ids = first_page
        .iter()
        .chain(&rest)
        .map(|schedule| schedule.id)
        .collect();
    assert_eq!(ids, expected);

    unnamed.cancel().await.unwrap();
    assert_eq!(listed(&host.service).await.len(), 2);
    for limit in [0, 257] {
        assert!(host
            .service
            .cron_schedules::<Probe>(None, limit)
            .await
            .is_err());
    }
    for name in [String::new(), "n".repeat(MAX_CRON_NAME_BYTES + 1)] {
        let rejected = host
            .service
            .declare_cron(&name, probe(), every_second(), options())
            .await;
        assert!(matches!(rejected, Err(CronScheduleError::InvalidName)));
    }
    let longest = "n".repeat(MAX_CRON_NAME_BYTES);
    let accepted = host
        .service
        .declare_cron(&longest, probe(), every_second(), options())
        .await
        .unwrap();
    let row = listed(&host.service)
        .await
        .into_iter()
        .find(|schedule| schedule.id == accepted.id())
        .unwrap();
    assert_eq!(row.name.as_deref(), Some(longest.as_str()));
    host.service.shutdown().await.unwrap();
}
