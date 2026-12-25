use super::cron_service::every_second;
use super::service_support::{Host, Probe, settings};
use super::support::DatabaseFixture;
use kxed_runtime::task::{
    CronCancelOutcome, CronSchedule, CronScheduleError, CronScheduleInfo, MAX_CRON_NAME_BYTES,
    TaskService,
};
use std::sync::Arc;

mod plan;
mod reconcile;

pub(super) fn every_minute() -> CronSchedule {
    CronSchedule::parse("0 * * * * * *").unwrap()
}

pub(super) fn probe() -> Probe {
    Probe {
        wait: false,
        failures: 0,
    }
}

pub(super) fn every_two_seconds() -> CronSchedule {
    CronSchedule::parse("*/2 * * * * *").unwrap()
}

pub(super) async fn listed(service: &TaskService) -> Vec<CronScheduleInfo> {
    service.cron_schedules::<Probe>(None, 256).await.unwrap()
}

pub(super) async fn idle_host(fixture: &DatabaseFixture, host: u32) -> Host {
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
        .declare_cron("probe", every_second(), probe())
        .await
        .unwrap();
    let repeated = host
        .service
        .declare_cron("probe", every_second(), probe())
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
        .declare_cron("probe", every_two_seconds(), probe())
        .await
        .unwrap();
    assert_eq!(changed.id(), first.id());
    let after = listed(&host.service).await;
    assert_eq!(
        after.len(),
        1,
        "the replaced plan must not keep firing beside the new one"
    );
    assert_eq!(after[0].id, first.id());
    assert_ne!(after[0].expression, before[0].expression);
    assert_eq!(first.cancel().await.unwrap(), CronCancelOutcome::Superseded);
    assert_eq!(listed(&host.service).await, after);
    host.service.shutdown().await.unwrap();

    let restarted = idle_host(&fixture, 2).await;
    let redeclared = restarted
        .service
        .declare_cron("probe", every_second(), probe())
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
        .declare_cron("probe", every_second(), probe())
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
        "the rebuilt plan has a new incarnation, so the cancelled handle is superseded"
    );
    assert_eq!(
        rebuilt.cancel().await.unwrap(),
        CronCancelOutcome::Cancelled
    );
    restarted.service.shutdown().await.unwrap();
}

/// 带 App 标记重新声明同名无标记计划时递增代次并保留游标，停机期间的积压照常补跑。
#[tokio::test]
async fn adding_the_app_marker_keeps_the_cursor() {
    let fixture = DatabaseFixture::new().await;
    let host = idle_host(&fixture, 1).await;
    let unmarked = host
        .service
        .declare_cron("probe", every_minute(), probe())
        .await
        .unwrap();
    let before = listed(&host.service).await;
    let marked = host
        .service
        .declare_app_cron("probe", every_minute(), probe(), 0)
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

#[tokio::test]
async fn named_plans_coexist_with_other_names_and_unnamed_schedules() {
    let fixture = DatabaseFixture::new().await;
    let host = idle_host(&fixture, 1).await;
    let nightly = host
        .service
        .declare_cron("nightly", every_second(), probe())
        .await
        .unwrap();
    let hourly = host
        .service
        .declare_cron("hourly", every_second(), probe())
        .await
        .unwrap();
    let unnamed = host
        .service
        .schedule_cron(every_second(), probe())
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
        assert!(
            host.service
                .cron_schedules::<Probe>(None, limit)
                .await
                .is_err()
        );
    }
    for name in [String::new(), "n".repeat(MAX_CRON_NAME_BYTES + 1)] {
        let rejected = host
            .service
            .declare_cron(&name, every_second(), probe())
            .await;
        assert!(matches!(rejected, Err(CronScheduleError::InvalidName)));
    }
    let longest = "n".repeat(MAX_CRON_NAME_BYTES);
    let accepted = host
        .service
        .declare_cron(&longest, every_second(), probe())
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
