use super::service_support::{options, settings, Host, Probe};
use super::support::{declaration, Fixture};
use fred::interfaces::LuaInterface;
use kxed_core::audit::Actor;
use kxed_task::storage::{CronAdmission, CronList, CronStore};
use kxed_task::{
    CronCancelOutcome, CronSchedule, CronScheduleId, TaskService, TaskSpec, MAX_CRON_SCHEDULE_PAGE,
};
use std::sync::Arc;

fn every_minute() -> CronSchedule {
    CronSchedule::parse("0 * * * * * *").unwrap()
}

fn probe() -> Probe {
    Probe {
        wait: false,
        failures: 0,
    }
}

async fn host(fixture: &Fixture, id: u32, scheduling: bool) -> Host {
    let mut settings = settings();
    settings.scheduling_enabled = scheduling;
    Host::with_settings(Arc::new(fixture.reconnect().await), id, settings).await
}

/// 按 id 升序翻完 `T` 的全部计划，同时证明每页都接在上一页之后。
async fn every_plan(service: &TaskService) -> Vec<CronScheduleId> {
    let mut ids = Vec::new();
    loop {
        let after = ids.last().copied();
        let page = service
            .cron_schedules::<Probe>(after, MAX_CRON_SCHEDULE_PAGE)
            .await
            .unwrap();
        ids.extend(page.iter().map(|schedule| schedule.id));
        if page.len() < MAX_CRON_SCHEDULE_PAGE {
            break;
        }
    }
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
    ids
}

/// 升级后 `App::cron` 首次带上 App 标记重新声明：换一代，但游标不变。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn adding_the_app_marker_keeps_the_cursor() {
    let fixture = Fixture::new().await;
    let idle = host(&fixture, 1, false).await;
    let unmarked = idle
        .service
        .declare_cron("probe", probe(), every_minute(), options())
        .await
        .unwrap();
    let before = idle.service.cron_schedules::<Probe>(None, 8).await.unwrap();
    let marked = idle
        .service
        .declare_app_cron("probe", probe(), every_minute(), options(), 1)
        .await
        .unwrap();
    assert_eq!(marked.id(), unmarked.id());
    let after = idle.service.cron_schedules::<Probe>(None, 8).await.unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].next_due, before[0].next_due);
    let outcome = unmarked.cancel().await.unwrap();
    assert_eq!(outcome, CronCancelOutcome::Superseded);
    assert_eq!(marked.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    idle.service.shutdown().await.unwrap();
    fixture.close().await;
}

/// 跨多页的启动对账：只取消带 App 标记、不再声明且代次不高于本进程的计划；只接纳请求的进程不对账。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn reconciliation_pages_through_many_plans_and_respects_generations() {
    let fixture = Fixture::new().await;
    let idle = host(&fixture, 1, false).await;
    let names: Vec<String> = (0..600).map(|index| format!("plan-{index:03}")).collect();
    let mut kept = Vec::new();
    for (index, name) in names.iter().enumerate() {
        let generation = if index < 500 { 1 } else { 2 };
        let service = &idle.service;
        let handle = service
            .declare_app_cron(name, probe(), every_minute(), options(), generation)
            .await
            .unwrap();
        if !(100..500).contains(&index) {
            kept.push(handle.id());
        }
    }
    let runtime = idle
        .service
        .declare_cron("runtime", probe(), every_minute(), options())
        .await
        .unwrap();
    kept.push(runtime.id());
    kept.sort();
    let declared: Vec<_> = names[..100]
        .iter()
        .map(|name| (Probe::IDENTITY, name.as_str()))
        .collect();
    let retired = idle.service.retire_undeclared_app_crons(&declared, 1).await;
    assert!(retired.unwrap().is_empty());
    assert_eq!(every_plan(&idle.service).await.len(), 601);
    idle.service.shutdown().await.unwrap();

    let scheduler = host(&fixture, 2, true).await;
    let retired = scheduler
        .service
        .retire_undeclared_app_crons(&declared, 1)
        .await
        .unwrap();
    assert_eq!(retired.len(), 400, "plans of generation 2 stay");
    assert_eq!(every_plan(&scheduler.service).await, kept);
    let retired = scheduler
        .service
        .retire_undeclared_app_crons(&declared, 2)
        .await
        .unwrap();
    assert_eq!(retired.len(), 100);
    assert_eq!(every_plan(&scheduler.service).await.len(), 101);
    scheduler.service.shutdown().await.unwrap();
    fixture.close().await;
}

fn schedule() -> CronAdmission {
    CronAdmission {
        id: uuid::Uuid::new_v4().simple().to_string().parse().unwrap(),
        task_type: declaration(),
        input: "schedule-input".into(),
        fingerprint: [3; 32],
        first_due_unix_millis: 0,
        actor: Actor::system(),
    }
}

async fn listed(fixture: &Fixture) -> Vec<CronScheduleId> {
    let mut ids: Vec<CronScheduleId> = Vec::new();
    loop {
        let request = CronList {
            task_type: declaration(),
            after: ids.last().copied(),
            limit: MAX_CRON_SCHEDULE_PAGE,
        };
        let page = fixture.store.list_cron(request).await.unwrap();
        ids.extend(page.iter().map(|record| record.admission.id));
        if page.len() < MAX_CRON_SCHEDULE_PAGE {
            return ids;
        }
    }
}

/// 字典序索引分页覆盖多页；升级前只在就绪集合里的计划由 list 分批补进索引（每次脚本至多 512 个），补齐后不留进度键。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn list_pages_by_the_id_index_and_backfills_plans_written_before_it() {
    let fixture = Fixture::new().await;
    let mut expected = Vec::new();
    for _ in 0..700 {
        let record = fixture.store.register_cron(schedule()).await.unwrap();
        expected.push(record.admission.id);
    }
    let cancelled = fixture.store.register_cron(schedule()).await.unwrap();
    let cancel = fixture.store.cancel_cron(
        cancelled.admission.id,
        cancelled.incarnation,
        std::time::Duration::from_secs(1),
        Actor::system(),
    );
    assert!(cancel.await.unwrap());
    expected.sort();
    assert_eq!(listed(&fixture).await, expected);

    let index = format!("{}:cron-index:", fixture.base());
    let removed: i64 = fixture
        .client
        .eval(
            "local n = 0; for _, key in ipairs(redis.call('KEYS', ARGV[1] .. '*')) do n = n + redis.call('DEL', key) end; return n",
            Vec::<String>::new(),
            vec![index],
        )
        .await
        .unwrap();
    assert_eq!(removed, 1);
    assert_eq!(listed(&fixture).await, expected);
    let (indexed, progress): (i64, i64) = fixture
        .client
        .eval(
            "local n = 0; for _, key in ipairs(redis.call('KEYS', ARGV[1] .. ':cron-index:*')) do n = n + redis.call('ZCARD', key) end; return {n, #redis.call('KEYS', ARGV[1] .. ':cron-backfill:*')}",
            Vec::<String>::new(),
            vec![fixture.base()],
        )
        .await
        .unwrap();
    assert_eq!(indexed, 700);
    assert_eq!(progress, 0);
    fixture.close().await;
}
