//! 显式内存模式的命名计划与持久模式同一语义：同名改内容是替换而不是并存，列举带名字，不同名字各是一条计划。

use crate::support;

use kxed_task::{CronCancelOutcome, CronOwnership, CronScheduleId, TaskService, TaskSettings};
use std::sync::Arc;
use std::time::Duration;
use support::cron::{every_minute, every_second, service_with, PeerPlacement};
use support::{options, EchoTask};

fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.cron_schedules = 8;
    settings.cron_occurrences = 8;
    settings.admission_deadline = Duration::from_millis(200);
    settings.control_deadline = Some(Duration::from_millis(200));
    settings
}

async fn rows(service: &TaskService) -> Vec<(CronScheduleId, Option<String>)> {
    service
        .cron_schedules::<EchoTask>(None, 256)
        .await
        .unwrap()
        .into_iter()
        .map(|schedule| (schedule.id, schedule.name))
        .collect()
}

#[tokio::test]
async fn a_changed_declaration_replaces_the_plan_with_the_same_name() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let first = service
        .declare_cron("nightly", EchoTask(vec![1]), every_minute(), options(128))
        .await
        .unwrap();
    let repeated = service
        .declare_cron("nightly", EchoTask(vec![1]), every_minute(), options(128))
        .await
        .unwrap();
    assert_eq!(repeated.id(), first.id());

    let changed = service
        .declare_cron("nightly", EchoTask(vec![2]), every_second(), options(128))
        .await
        .unwrap();
    assert_eq!(
        rows(&service).await,
        vec![(changed.id(), Some("nightly".to_owned()))],
        "the old plan must not keep firing beside the new one"
    );
    assert_eq!(
        first.cancel().await.unwrap(),
        CronCancelOutcome::AlreadyCancelled
    );

    let hourly = service
        .declare_cron("hourly", EchoTask(vec![2]), every_second(), options(128))
        .await
        .unwrap();
    assert_ne!(
        hourly.id(),
        changed.id(),
        "the same content under another name is another plan"
    );
    let unnamed = service
        .schedule_cron(EchoTask(vec![2]), every_second(), options(128))
        .await
        .unwrap();
    let mut listed = rows(&service).await;
    listed.sort_by(|left, right| left.1.cmp(&right.1));
    assert_eq!(
        listed,
        vec![
            (unnamed.id(), None),
            (hourly.id(), Some("hourly".to_owned())),
            (changed.id(), Some("nightly".to_owned())),
        ]
    );
    service.shutdown().await.unwrap();
}

/// 滚动发布：旧进程宣告给对端的旧内容仍在对端，新进程以同名声明新内容并宣告，对端只留新的那条。
#[tokio::test]
async fn a_newer_declaration_from_another_process_retires_the_older_namesake() {
    let peer = Arc::new(TaskService::new(settings()).unwrap());
    peer.register_normal::<EchoTask>().unwrap();
    let previous = service_with(
        settings(),
        PeerPlacement::new(peer.clone(), CronOwnership::Foreign),
    );
    previous.register_normal::<EchoTask>().unwrap();
    let old = previous
        .declare_cron("nightly", EchoTask(vec![1]), every_minute(), options(128))
        .await
        .unwrap();
    assert_eq!(
        rows(&peer).await,
        vec![(old.id(), Some("nightly".to_owned()))]
    );

    // 声明时刻按毫秒比较，隔开一毫秒以上新声明才确定更新。
    tokio::time::sleep(Duration::from_millis(5)).await;
    let next = service_with(
        settings(),
        PeerPlacement::new(peer.clone(), CronOwnership::Foreign),
    );
    next.register_normal::<EchoTask>().unwrap();
    let new = next
        .declare_cron("nightly", EchoTask(vec![2]), every_minute(), options(128))
        .await
        .unwrap();
    assert_ne!(new.id(), old.id());
    assert_eq!(
        rows(&peer).await,
        vec![(new.id(), Some("nightly".to_owned()))],
        "the peer keeps only the newest declaration of a name"
    );
    next.shutdown().await.unwrap();
    previous.shutdown().await.unwrap();
    peer.as_ref().shutdown().await.unwrap();
}
