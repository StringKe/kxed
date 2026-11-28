//! 显式内存模式的命名计划与持久模式同一语义：同名改内容是替换而不是并存，列举带名字，不同名字各是一条计划。

use crate::support;

use kxed_runtime::task::{
    CronCancelOutcome, CronOwnership, CronReadError, CronSchedule, CronScheduleId,
    CronSchedulePage, TaskService, TaskSettings, TaskSpec,
};
use std::sync::Arc;
use std::time::Duration;
use support::cron::{every_minute, every_second, service_with, PeerPlacement};
use support::{EchoTask, OriginTask};

fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.cron_schedules = 8;
    settings.cron_occurrences = 8;
    settings.admission_timeout = Duration::from_millis(200);
    settings.control_timeout = Some(Duration::from_millis(200));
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
        .declare_cron("nightly", every_minute(), EchoTask(vec![1]))
        .await
        .unwrap();
    let repeated = service
        .declare_cron("nightly", every_minute(), EchoTask(vec![1]))
        .await
        .unwrap();
    assert_eq!(repeated.id(), first.id());

    let changed = service
        .declare_cron("nightly", every_second(), EchoTask(vec![2]))
        .await
        .unwrap();
    assert_eq!(
        rows(&service).await,
        vec![(changed.id(), Some("nightly".to_owned()))],
        "the superseded plan must not keep firing beside the replacement"
    );
    assert_eq!(
        first.cancel().await.unwrap(),
        CronCancelOutcome::AlreadyCancelled
    );

    let hourly = service
        .declare_cron("hourly", every_second(), EchoTask(vec![2]))
        .await
        .unwrap();
    assert_ne!(
        hourly.id(),
        changed.id(),
        "the same content under another name is another plan"
    );
    let unnamed = service
        .schedule_cron(every_second(), EchoTask(vec![2]))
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

/// 每年一次，用例运行期间不会触发。
fn yearly() -> CronSchedule {
    CronSchedule::parse("0 0 0 1 1 * *").unwrap()
}

fn listed(page: &CronSchedulePage) -> Vec<(&str, CronScheduleId)> {
    page.rows
        .iter()
        .map(|row| (row.task.as_str(), row.info.id))
        .collect()
}

/// 显式内存模式的 `cron list` 一页：本进程持有的计划都有声明，跨声明按 id 升序，`next` 只在后面确有计划时给出，写错的名字是 UnknownTask。
#[tokio::test]
async fn the_operations_page_lists_held_plans_of_every_declaration_in_id_order() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    service.register_normal::<OriginTask>().unwrap();
    let mut held = Vec::new();
    for index in 0..2 {
        let echo_name = format!("echo-{index}");
        let echo = service.declare_cron(&echo_name, yearly(), EchoTask(vec![1]));
        held.push((EchoTask::NAME, echo.await.unwrap().id()));
        let origin_name = format!("origin-{index}");
        let origin = service.declare_cron(&origin_name, yearly(), OriginTask);
        held.push((OriginTask::NAME, origin.await.unwrap().id()));
    }
    held.sort_by_key(|(_, id)| *id);

    let all = service.cron_schedule_page(None, None, 256).await.unwrap();
    assert_eq!(listed(&all), held);
    assert!(all.rows.iter().all(|row| row.declared));
    assert_eq!(all.next, None);
    let first = service.cron_schedule_page(None, None, 3).await.unwrap();
    assert_eq!(listed(&first), held[..3]);
    assert_eq!(first.next, Some(held[2].1));
    let rest = service
        .cron_schedule_page(None, first.next, 3)
        .await
        .unwrap();
    assert_eq!(listed(&rest), held[3..]);
    assert_eq!(rest.next, None);
    let exact = service.cron_schedule_page(None, None, held.len()).await;
    assert_eq!(exact.unwrap().next, None, "a full last page has no next");

    let echo: Vec<_> = held
        .iter()
        .copied()
        .filter(|(task, _)| *task == EchoTask::NAME)
        .collect();
    let own = service
        .cron_schedule_page(Some(EchoTask::NAME), None, 1)
        .await;
    let own = own.unwrap();
    assert_eq!(listed(&own), echo[..1]);
    assert_eq!(own.next, Some(echo[0].1));
    assert!(own.rows.iter().all(|row| row.declared));
    let typo = service
        .cron_schedule_page(Some("test.ecoh"), None, 256)
        .await;
    assert_eq!(
        typo,
        Err(CronReadError::UnknownTask("test.ecoh".to_owned()))
    );
    service.shutdown().await.unwrap();
}

/// 滚动发布：对端持有前一个进程的先前宣告时，新进程以同名声明新内容并宣告后，对端仅保留新声明。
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
        .declare_cron("nightly", every_minute(), EchoTask(vec![1]))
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
        .declare_cron("nightly", every_minute(), EchoTask(vec![2]))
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
