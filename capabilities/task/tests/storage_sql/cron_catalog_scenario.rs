use crate::service_support::{settings, Host, Probe};
use kxed_task::storage::{CronCatalog, StoredTaskType, TaskStore, TaskStoreError};
use kxed_task::{
    key_of, CronCancelOutcome, CronReadError, CronSchedule, CronScheduleId, CronSchedulePage,
    NormalTask, TaskCtx, TaskMode, TaskService, TaskSpec, MAX_CRON_SCHEDULE_PAGE,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// 与 `Probe` 并存的第二个声明；读取方不注册它时，它的计划就是遗留计划。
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

fn probe() -> Probe {
    Probe {
        wait: false,
        failures: 0,
    }
}

fn every_minute() -> CronSchedule {
    CronSchedule::parse("0 * * * * * *").unwrap()
}

fn stored_type<T: TaskSpec>() -> StoredTaskType {
    StoredTaskType {
        kind: T::KEY,
        name: T::NAME.to_owned(),
        version: T::VERSION,
    }
}

/// 不调度的进程：计划只留在存储里，列表不随触发变化。
async fn idle_host(store: Arc<dyn TaskStore>, id: u32) -> Host {
    let mut idle = settings();
    idle.scheduling_enabled = false;
    Host::with_settings(store, id, idle).await
}

async fn declare<T: TaskSpec + Clone>(
    service: &TaskService,
    count: usize,
    task: T,
) -> Vec<CronScheduleId> {
    let mut ids = Vec::new();
    for index in 0..count {
        let name = format!("plan-{index}");
        let handle = service.declare_cron(&name, every_minute(), task.clone());
        ids.push(handle.await.unwrap().id());
    }
    ids.sort();
    ids
}

fn merged(groups: [&[CronScheduleId]; 2]) -> Vec<CronScheduleId> {
    let mut ids = groups.concat();
    ids.sort();
    ids
}

fn ids(page: &CronSchedulePage) -> Vec<CronScheduleId> {
    page.rows.iter().map(|row| row.info.id).collect()
}

/// 沿 `next` 读到没有下一页为止；`next` 指向空页或原地不动都在这里失败。
async fn every_page(
    service: &TaskService,
    task: Option<&str>,
    limit: usize,
) -> Vec<CronSchedulePage> {
    let mut pages: Vec<CronSchedulePage> = Vec::new();
    loop {
        let after = pages.last().and_then(|page| page.next);
        let page = service.cron_schedule_page(task, after, limit).await;
        let page = page.unwrap();
        assert!(
            !page.rows.is_empty() || pages.is_empty(),
            "next led to an empty page"
        );
        assert!(page.rows.len() <= limit);
        let done = page.next.is_none();
        if let Some(next) = page.next {
            assert_eq!(
                page.rows.len(),
                limit,
                "next is only given after a full page"
            );
            assert_eq!(Some(next), page.rows.last().map(|row| row.info.id));
        }
        pages.push(page);
        if done {
            return pages;
        }
    }
}

fn all_ids(pages: &[CronSchedulePage]) -> Vec<CronScheduleId> {
    pages.iter().flat_map(ids).collect()
}

async fn catalog_ids(
    store: &Arc<dyn TaskStore>,
    request: CronCatalog,
) -> (Vec<CronScheduleId>, bool) {
    let page = store.cron_catalog(request).await;
    let page = page.unwrap_or_else(|error| panic!("cron_catalog failed: {error}"));
    let ids = page.schedules.iter().map(|record| record.admission.id);
    (ids.collect(), page.covers_undeclared)
}

/// 两个声明各有多条计划：一页是全局 id 序的前 `limit` 条，沿 `next` 读到底不重不漏，恰好读满的最后一页不带 `next`。
pub async fn pages_follow_one_id_order_across_declarations(
    store: Arc<dyn TaskStore>,
    lists_undeclared: bool,
) {
    let host = idle_host(store.clone(), 1).await;
    host.service.register_normal::<Second>().unwrap();
    let service = &host.service;
    let probes = declare(service, 3, probe()).await;
    let seconds = declare(service, 3, Second(1)).await;
    let expected = merged([&probes, &seconds]);
    assert_eq!(expected.len(), 6, "the two declarations do not share ids");
    let grouped = [probes.clone(), seconds.clone()].concat();
    let swapped = [seconds.clone(), probes.clone()].concat();
    assert!(
        expected != grouped && expected != swapped,
        "ids interleave, so a page per declaration differs from the global order"
    );

    let first = service.cron_schedule_page(None, None, 4).await.unwrap();
    assert_eq!(ids(&first), expected[..4]);
    assert_eq!(first.next, Some(expected[3]));
    assert_eq!(first.undeclared_listed, lists_undeclared);
    for row in &first.rows {
        let owner = if probes.contains(&row.info.id) {
            Probe::NAME
        } else {
            Second::NAME
        };
        assert_eq!(row.task, owner);
        assert!(row.declared && row.info.next_due.is_some());
    }
    let rest = service.cron_schedule_page(None, first.next, 4).await;
    let rest = rest.unwrap();
    assert_eq!(ids(&rest), expected[4..]);
    assert_eq!(rest.next, None);

    for (limit, page_count) in [(1, 6), (2, 3), (3, 2), (5, 2), (6, 1), (256, 1)] {
        let pages = every_page(service, None, limit).await;
        assert_eq!(all_ids(&pages), expected, "limit {limit}");
        assert_eq!(pages.len(), page_count, "limit {limit}");
    }

    for (name, own) in [(Probe::NAME, &probes), (Second::NAME, &seconds)] {
        let pages = every_page(service, Some(name), 2).await;
        assert_eq!(&all_ids(&pages), own);
        assert_eq!(pages.len(), 2);
        assert!(pages.iter().all(|page| !page.undeclared_listed));
        assert!(pages[0]
            .rows
            .iter()
            .all(|row| row.task == name && row.declared));
    }

    let declared = vec![stored_type::<Probe>(), stored_type::<Second>()];
    let head = CronCatalog {
        declared: declared.clone(),
        only_declared: false,
        after: None,
        limit: 4,
    };
    let (listed, covers) = catalog_ids(&store, head).await;
    assert_eq!(listed, expected[..4]);
    assert_eq!(covers, lists_undeclared);
    let tail = CronCatalog {
        declared,
        only_declared: true,
        after: Some(expected[3]),
        limit: 4,
    };
    assert_eq!(catalog_ids(&store, tail).await.0, expected[4..]);
    let single = CronCatalog {
        declared: vec![stored_type::<Second>()],
        only_declared: true,
        after: None,
        limit: MAX_CRON_SCHEDULE_PAGE,
    };
    assert_eq!(catalog_ids(&store, single).await.0, seconds);

    // 已取消的计划不再列出；它的 id 仍可作游标，从它之后接着读。
    let gone = expected[2];
    let handle = service.lookup_schedule::<Probe>(gone).await;
    let outcome = match handle {
        Ok(handle) => handle.cancel().await.unwrap(),
        Err(_) => {
            let handle = service.lookup_schedule::<Second>(gone).await.unwrap();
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

/// 写入方声明了 `Second`，读取方没有：能跨声明查询的存储把它的计划列为未声明，只能按声明枚举的存储不列并如实报告。
pub async fn schedules_of_a_removed_declaration_are_listed_as_undeclared(
    writer: Arc<dyn TaskStore>,
    reader: Arc<dyn TaskStore>,
    lists_undeclared: bool,
) {
    let before = idle_host(writer, 1).await;
    before.service.register_normal::<Second>().unwrap();
    let probes = declare(&before.service, 2, probe()).await;
    let seconds = declare(&before.service, 3, Second(2)).await;
    before.service.shutdown().await.unwrap();

    let after = idle_host(reader.clone(), 2).await;
    let service = &after.service;
    let expected = if lists_undeclared {
        merged([&probes, &seconds])
    } else {
        probes.clone()
    };
    for limit in [2, 5, 256] {
        let pages = every_page(service, None, limit).await;
        assert_eq!(all_ids(&pages), expected, "limit {limit}");
        for row in pages.iter().flat_map(|page| &page.rows) {
            let leftover = seconds.contains(&row.info.id);
            assert_eq!(row.declared, !leftover);
            let owner = if leftover { Second::NAME } else { Probe::NAME };
            assert_eq!(row.task, owner);
        }
        assert!(pages
            .iter()
            .all(|page| page.undeclared_listed == lists_undeclared));
    }

    let own = service.cron_schedule_page(Some(Probe::NAME), None, 256);
    let own = own.await.unwrap();
    assert_eq!(ids(&own), probes);
    assert!(!own.undeclared_listed);
    let unknown = service.cron_schedule_page(Some(Second::NAME), None, 256);
    assert_eq!(
        unknown.await,
        Err(CronReadError::UnknownTask(Second::NAME.to_owned()))
    );

    let nothing_declared = |only_declared| CronCatalog {
        declared: Vec::new(),
        only_declared,
        after: None,
        limit: MAX_CRON_SCHEDULE_PAGE,
    };
    let (listed, covers) = catalog_ids(&reader, nothing_declared(false)).await;
    assert_eq!(covers, lists_undeclared);
    if lists_undeclared {
        assert_eq!(listed, merged([&probes, &seconds]));
    } else {
        assert!(listed.is_empty());
    }
    let (listed, _) = catalog_ids(&reader, nothing_declared(true)).await;
    assert!(listed.is_empty());
    after.service.shutdown().await.unwrap();
}

/// 页长只接受 1 到 `MAX_CRON_SCHEDULE_PAGE`；游标是类型化的 id，落在数据之外时得到整表或空页，不报错。
pub async fn limits_and_cursors_outside_the_data_have_defined_outcomes(store: Arc<dyn TaskStore>) {
    let host = idle_host(store.clone(), 1).await;
    let service = &host.service;
    let probes = declare(service, 2, probe()).await;

    for limit in [0, MAX_CRON_SCHEDULE_PAGE + 1, usize::MAX] {
        for task in [None, Some(Probe::NAME)] {
            let rejected = service.cron_schedule_page(task, None, limit).await;
            assert_eq!(rejected, Err(CronReadError::InvalidLimit), "limit {limit}");
        }
        let request = CronCatalog {
            declared: vec![stored_type::<Probe>()],
            only_declared: false,
            after: None,
            limit,
        };
        let rejected = store.cron_catalog(request).await;
        assert!(
            matches!(rejected, Err(TaskStoreError::InvalidRecord)),
            "limit {limit}"
        );
    }
    let unnamed = CronCatalog {
        declared: vec![StoredTaskType {
            name: String::new(),
            ..stored_type::<Probe>()
        }],
        only_declared: false,
        after: None,
        limit: 1,
    };
    let rejected = store.cron_catalog(unnamed).await;
    assert!(matches!(rejected, Err(TaskStoreError::InvalidRecord)));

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
