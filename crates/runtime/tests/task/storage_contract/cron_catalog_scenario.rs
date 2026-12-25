use crate::service_support::{Host, Probe, settings};
use kxed_runtime::task::storage::{CronCatalog, TaskStore, TaskStoreError};
use kxed_runtime::task::{
    CronCancelOutcome, CronReadError, CronSchedule, CronScheduleId, CronSchedulePage,
    MAX_CRON_SCHEDULE_PAGE, NormalTask, TaskCtx, TaskMode, TaskService, TaskSpec, key_of,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// 与 `Probe` 并存的第二个声明；读取方未注册该声明时，其计划在目录中标为未声明。
#[derive(Clone, Serialize, Deserialize)]
pub struct Second(pub u8);

impl TaskSpec for Second {
    type Output = u8;
    type Error = String;
    const KEY: u64 = key_of("cron_catalog_test.Second");
    const NAME: &'static str = "cron_catalog_test.Second";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}

impl NormalTask for Second {
    async fn run(self, _: &TaskCtx) -> Result<u8, String> {
        Ok(self.0)
    }
}

pub fn probe() -> Probe {
    Probe {
        wait: false,
        failures: 0,
    }
}

fn every_minute() -> CronSchedule {
    CronSchedule::parse("0 * * * * * *").unwrap()
}

/// 不调度的进程：计划只留在存储里，列表不随触发变化。
pub async fn idle_host(store: Arc<dyn TaskStore>, id: u32) -> Host {
    let mut idle = settings();
    idle.scheduling_enabled = false;
    Host::with_settings(store, id, idle).await
}

pub async fn declare<T: TaskSpec + Clone>(
    service: &TaskService,
    names: impl IntoIterator<Item = usize>,
    task: T,
) -> Vec<CronScheduleId> {
    let mut ids = Vec::new();
    for index in names {
        let name = format!("plan-{index}");
        let handle = service.declare_cron(&name, every_minute(), task.clone());
        ids.push(handle.await.unwrap().id());
    }
    ids.sort();
    ids
}

pub fn merged(groups: [&[CronScheduleId]; 2]) -> Vec<CronScheduleId> {
    let mut ids = groups.concat();
    ids.sort();
    ids
}

/// 计划 id 由名字派生；全局 id 序与「先一个声明、再另一个」都不同时，按声明分页的实现才会给出错的页。
fn interleaved(first: &[CronScheduleId], second: &[CronScheduleId]) -> bool {
    let expected = merged([first, second]);
    expected != [first, second].concat() && expected != [second, first].concat()
}

/// 两个声明各 3 条起步，不交错就继续给 `Second` 追加计划，用例自己造出 id 交错的前提。
async fn interleaving(service: &TaskService) -> (Vec<CronScheduleId>, Vec<CronScheduleId>) {
    let probes = declare(service, 0..3, probe()).await;
    let mut seconds = declare(service, 0..3, Second(1)).await;
    for extra in 3..64 {
        if interleaved(&probes, &seconds) {
            return (probes, seconds);
        }
        seconds = merged([&seconds, &declare(service, [extra], Second(1)).await]);
    }
    panic!("ids of two declarations did not interleave within 64 plans");
}

fn ids(page: &CronSchedulePage) -> Vec<CronScheduleId> {
    page.rows.iter().map(|row| row.info.id).collect()
}

/// 沿 `next` 读到没有下一页为止；`next` 指向空页或原地不动都在这里失败。
pub async fn every_page(
    service: &TaskService,
    task: Option<&str>,
    limit: usize,
) -> Vec<CronSchedulePage> {
    let mut pages: Vec<CronSchedulePage> = Vec::new();
    loop {
        let after = pages.last().and_then(|page| page.next);
        let page = service
            .cron_schedule_page(task, after, limit)
            .await
            .unwrap();
        assert!(
            !page.rows.is_empty() || pages.is_empty(),
            "next led to an empty page"
        );
        assert!(page.rows.len() <= limit);
        if let Some(next) = page.next {
            assert_eq!(
                page.rows.len(),
                limit,
                "next is only given after a full page"
            );
            assert_eq!(Some(next), page.rows.last().map(|row| row.info.id));
        }
        let done = page.next.is_none();
        pages.push(page);
        if done {
            return pages;
        }
    }
}

pub fn all_ids(pages: &[CronSchedulePage]) -> Vec<CronScheduleId> {
    pages.iter().flat_map(ids).collect()
}

pub async fn catalog_ids(store: &Arc<dyn TaskStore>, request: CronCatalog) -> Vec<CronScheduleId> {
    let page = store.cron_catalog(request).await;
    let page = page.unwrap_or_else(|error| panic!("cron_catalog failed: {error}"));
    page.iter().map(|record| record.admission.id).collect()
}

pub fn catalog(tasks: Option<&[&str]>, after: Option<CronScheduleId>, limit: usize) -> CronCatalog {
    CronCatalog {
        tasks: tasks.map(|tasks| tasks.iter().map(|&task| task.to_owned()).collect()),
        after,
        limit,
    }
}

/// 两个声明各有多条计划：一页是全局 id 序的前 `limit` 条，沿 `next` 读到底不重不漏，恰好读满的最后一页不带 `next`。
pub async fn pages_follow_one_id_order_across_declarations(store: Arc<dyn TaskStore>) {
    let host = idle_host(store.clone(), 1).await;
    host.service.register_normal::<Second>().unwrap();
    let service = &host.service;
    let (probes, seconds) = interleaving(service).await;
    let expected = merged([&probes, &seconds]);
    let total = expected.len();

    let first = service.cron_schedule_page(None, None, 4).await.unwrap();
    assert_eq!(ids(&first), expected[..4]);
    assert_eq!(first.next, Some(expected[3]));
    for row in &first.rows {
        let owner = if probes.contains(&row.info.id) {
            Probe::NAME
        } else {
            Second::NAME
        };
        assert_eq!(row.task, owner);
        assert!(row.declared && row.info.next_due.is_some());
    }
    let rest = service
        .cron_schedule_page(None, first.next, 4)
        .await
        .unwrap();
    assert_eq!(ids(&rest), expected[4..total.min(8)]);
    assert_eq!(rest.next.is_some(), total > 8);

    for limit in [1, 2, 3, 5, total, 256] {
        let pages = every_page(service, None, limit).await;
        assert_eq!(all_ids(&pages), expected, "limit {limit}");
        assert_eq!(pages.len(), total.div_ceil(limit), "limit {limit}");
    }

    for (name, own) in [(Probe::NAME, &probes), (Second::NAME, &seconds)] {
        let pages = every_page(service, Some(name), 2).await;
        assert_eq!(&all_ids(&pages), own);
        assert_eq!(pages.len(), own.len().div_ceil(2));
        assert!(
            pages[0]
                .rows
                .iter()
                .all(|row| row.task == name && row.declared)
        );
    }

    let both = [Probe::NAME, Second::NAME];
    assert_eq!(
        catalog_ids(&store, catalog(None, None, 4)).await,
        expected[..4]
    );
    let tail = catalog(Some(&both), Some(expected[3]), MAX_CRON_SCHEDULE_PAGE);
    assert_eq!(catalog_ids(&store, tail).await, expected[4..]);
    let single = catalog(Some(&[Second::NAME]), None, MAX_CRON_SCHEDULE_PAGE);
    assert_eq!(catalog_ids(&store, single).await, seconds);

    // 已取消的计划从目录排除；其 id 仍可作为分页游标继续向后读取。
    let gone = expected[2];
    let outcome = match service.lookup_cron::<Probe>(gone).await {
        Ok(handle) => handle.cancel().await.unwrap(),
        Err(_) => {
            let handle = service.lookup_cron::<Second>(gone).await.unwrap();
            handle.cancel().await.unwrap()
        }
    };
    assert_eq!(outcome, CronCancelOutcome::Cancelled);
    let remaining: Vec<_> = expected.iter().copied().filter(|id| *id != gone).collect();
    assert_eq!(all_ids(&every_page(service, None, 2).await), remaining);
    let after_gone = service.cron_schedule_page(None, Some(gone), 256).await;
    assert_eq!(ids(&after_gone.unwrap()), expected[3..]);
    host.service.shutdown().await.unwrap();
}

/// 写入方声明了 `Second`，读取方没有：它的计划列为 undeclared，`--task` 写它存下的名字也能单独筛出。
pub async fn schedules_of_a_removed_declaration(
    writer: Arc<dyn TaskStore>,
    reader: Arc<dyn TaskStore>,
) {
    let before = idle_host(writer, 1).await;
    before.service.register_normal::<Second>().unwrap();
    let probes = declare(&before.service, 0..2, probe()).await;
    let seconds = declare(&before.service, 0..3, Second(2)).await;
    before.service.shutdown().await.unwrap();

    let after = idle_host(reader.clone(), 2).await;
    let service = &after.service;
    for limit in [2, 5, 256] {
        let pages = every_page(service, None, limit).await;
        assert_eq!(
            all_ids(&pages),
            merged([&probes, &seconds]),
            "limit {limit}"
        );
        for row in pages.iter().flat_map(|page| &page.rows) {
            let leftover = seconds.contains(&row.info.id);
            assert_eq!(row.declared, !leftover);
            assert_eq!(row.task, if leftover { Second::NAME } else { Probe::NAME });
        }
    }

    let own = service.cron_schedule_page(Some(Probe::NAME), None, 256);
    assert_eq!(ids(&own.await.unwrap()), probes);
    let pages = every_page(service, Some(Second::NAME), 2).await;
    assert_eq!(all_ids(&pages), seconds);
    let rows = pages.iter().flat_map(|page| &page.rows);
    assert!(
        rows.into_iter()
            .all(|row| row.task == Second::NAME && !row.declared)
    );
    let typo = "cron_catalog_test.Secnod";
    let unknown = service.cron_schedule_page(Some(typo), None, 256).await;
    assert_eq!(unknown, Err(CronReadError::UnknownTask(typo.to_owned())));
    let past = service.cron_schedule_page(Some(typo), Some(probes[0]), 256);
    assert!(
        past.await.unwrap().rows.is_empty(),
        "a cursor past the start is an empty page"
    );
    let named = service
        .cron_schedules_by_name(Second::NAME, None, 256)
        .await;
    assert_eq!(
        named,
        Err(CronReadError::UnknownTask(Second::NAME.to_owned()))
    );

    let everything = catalog_ids(&reader, catalog(None, None, MAX_CRON_SCHEDULE_PAGE)).await;
    assert_eq!(everything, merged([&probes, &seconds]));
    let nobody = catalog(Some(&[typo]), None, MAX_CRON_SCHEDULE_PAGE);
    assert!(catalog_ids(&reader, nobody).await.is_empty());
    after.service.shutdown().await.unwrap();
}

/// 页长只接受 1 到 `MAX_CRON_SCHEDULE_PAGE`；名字表不能为空或含非法名字；游标落在数据之外时得到整表或空页，不报错。
pub async fn limits_and_cursors_outside_the_data_have_defined_outcomes(store: Arc<dyn TaskStore>) {
    let host = idle_host(store.clone(), 1).await;
    let service = &host.service;
    let probes = declare(service, 0..2, probe()).await;

    for limit in [0, MAX_CRON_SCHEDULE_PAGE + 1, usize::MAX] {
        for task in [None, Some(Probe::NAME)] {
            let rejected = service.cron_schedule_page(task, None, limit).await;
            assert_eq!(rejected, Err(CronReadError::InvalidLimit), "limit {limit}");
        }
        let rejected = store.cron_catalog(catalog(None, None, limit)).await;
        assert!(
            matches!(rejected, Err(TaskStoreError::InvalidRecord)),
            "limit {limit}"
        );
    }
    let invalid: [&[&str]; 3] = [&[], &[""], &["has space"]];
    for tasks in invalid {
        let rejected = store.cron_catalog(catalog(Some(tasks), None, 1)).await;
        assert!(
            matches!(rejected, Err(TaskStoreError::InvalidRecord)),
            "{tasks:?}"
        );
    }

    let widest = service.cron_schedule_page(None, None, MAX_CRON_SCHEDULE_PAGE);
    let widest = widest.await.unwrap();
    assert_eq!(ids(&widest), probes);
    assert_eq!(widest.next, None);

    let before_all = CronScheduleId::from_bytes([0; 16]);
    let past_all = CronScheduleId::from_bytes([0xff; 16]);
    for task in [None, Some(Probe::NAME)] {
        let page = service.cron_schedule_page(task, Some(before_all), 1).await;
        let page = page.unwrap();
        assert_eq!(ids(&page), probes[..1]);
        assert_eq!(page.next, Some(probes[0]));
        for cursor in [probes[1], past_all] {
            let page = service.cron_schedule_page(task, Some(cursor), 1).await;
            let page = page.unwrap();
            assert!(page.rows.is_empty());
            assert_eq!(page.next, None);
        }
    }
    for text in ["", "next", &format!("0x{}", &probes[0].to_string()[2..])] {
        assert!(text.parse::<CronScheduleId>().is_err(), "{text}");
    }
    assert_eq!(probes[0].to_string().parse(), Ok(probes[0]));
    host.service.shutdown().await.unwrap();
}
