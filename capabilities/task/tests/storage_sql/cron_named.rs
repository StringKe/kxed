use super::cron_service::every_second;
use super::service_support::{options, settings, Host, Probe};
use super::support::DatabaseFixture;
use kxed_task::{
    CronCancelOutcome, CronSchedule, CronScheduleError, CronScheduleInfo, TaskService,
    MAX_CRON_NAME_BYTES,
};
use std::sync::Arc;
use std::time::Duration;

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
    restarted.service.shutdown().await.unwrap();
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
    host.service.shutdown().await.unwrap();
}
