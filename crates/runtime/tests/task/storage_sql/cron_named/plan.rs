//! `list_cron` 在真实 SQL 服务器上的执行计划，与上万个命名计划下启动对账和列举的耗时。

use super::{idle_host, probe};
use crate::service_support::{Host, Probe, STORAGE_SETTLE, settings};
use crate::support::{DatabaseFixture, TemporaryDatabase, connect};
use futures_util::stream::{self, StreamExt};
use kxed_runtime::task::storage::TaskStoreError;
use kxed_runtime::task::{
    CronSchedule, CronScheduleError, CronScheduleId, MAX_CRON_SCHEDULE_PAGE, NormalTask, TaskCtx,
    TaskMode, TaskService, TaskSpec,
};
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// 每年一次：用例运行期间不会到期，扫描与触发不参与。
fn yearly() -> CronSchedule {
    CronSchedule::parse("0 0 0 1 1 *").unwrap()
}

/// 同一服务器上的独立新库，避免共享测试库长期增删后的索引膨胀影响 PostgreSQL 执行计划选择；夹具排在前面以先释放连接。
async fn fresh() -> (DatabaseFixture, TemporaryDatabase) {
    let url = std::env::var("KXED_TEST_TASK_DATABASE_URL").expect(
        "execution plan cases require KXED_TEST_TASK_DATABASE_URL for PostgreSQL, MySQL or TiDB",
    );
    let admin = connect(&url).await;
    let database = TemporaryDatabase::database(&admin, &url, "kxed_cron_plan").await;
    admin.close().await.unwrap();
    let fixture = DatabaseFixture::at(database.url.clone(), tempfile::tempdir().unwrap()).await;
    server(&fixture);
    (fixture, database)
}

fn server(fixture: &DatabaseFixture) -> DbBackend {
    let backend = fixture.database.get_database_backend();
    assert_ne!(
        backend,
        DbBackend::Sqlite,
        "execution plan cases require KXED_TEST_TASK_DATABASE_URL for PostgreSQL, MySQL or TiDB"
    );
    backend
}

/// 同一 namespace 里另一类声明，它的计划要被按声明列举的索引前缀排除在外。
#[derive(Clone, Serialize, Deserialize)]
struct Neighbour;

impl TaskSpec for Neighbour {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_360;
    const NAME: &'static str = "test.cron-plan-neighbour";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}

impl NormalTask for Neighbour {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

/// 运行期 `declare_cron` 建 `count` 个命名计划，返回升序 id。
async fn declare_many<T: TaskSpec + Clone>(
    service: &TaskService,
    count: usize,
    task: T,
) -> Vec<CronScheduleId> {
    let declared = stream::iter(0..count).map(|index| {
        let task = task.clone();
        async move {
            let name = format!("plan-{index:05}");
            let declare = async {
                loop {
                    match service.declare_cron(&name, yearly(), task.clone()).await {
                        Ok(handle) => return handle.id(),
                        Err(CronScheduleError::Storage(
                            TaskStoreError::CronCommitUnknown(_) | TaskStoreError::Overloaded,
                        )) => {}
                        Err(error) => panic!("{error:?}"),
                    }
                }
            };
            tokio::time::timeout(STORAGE_SETTLE, declare).await.unwrap()
        }
    });
    let mut ids: Vec<CronScheduleId> = declared.buffer_unordered(4).collect().await;
    ids.sort();
    ids
}

/// 按 id 升序翻完 `Probe` 的全部计划。
async fn every_plan(service: &TaskService) -> Vec<CronScheduleId> {
    let mut ids = Vec::new();
    loop {
        let after = ids.last().copied();
        let page = service.cron_schedules::<Probe>(after, MAX_CRON_SCHEDULE_PAGE);
        let page = page.await.unwrap();
        ids.extend(page.iter().map(|schedule| schedule.id));
        if page.len() < MAX_CRON_SCHEDULE_PAGE {
            return ids;
        }
    }
}

/// 将本 namespace 的计划复制到另外三个 namespace，模拟多应用共用单表，使主键范围扫描与声明索引产生过滤行数差异。
async fn share_the_table(fixture: &DatabaseFixture) {
    let backend = server(fixture);
    let schema = match backend {
        DbBackend::Postgres => "current_schema()",
        _ => "DATABASE()",
    };
    let listing = format!(
        "SELECT column_name AS name FROM information_schema.columns WHERE table_name = 'kxed_cron_schedules' AND table_schema = {schema}"
    );
    let rows = fixture
        .database
        .query_all_raw(Statement::from_string(backend, listing))
        .await
        .unwrap();
    let columns: Vec<String> = rows
        .iter()
        .map(|row| row.try_get::<String>("", "name").unwrap().to_lowercase())
        .collect();
    assert!(
        columns.iter().any(|column| column == "namespace"),
        "{columns:?}"
    );
    for copy in 0..3 {
        let values: Vec<String> = columns
            .iter()
            .map(|column| match column.as_str() {
                "namespace" => format!("'{}-{copy}'", fixture.namespace),
                other => other.to_owned(),
            })
            .collect();
        let insert = format!(
            "INSERT INTO kxed_cron_schedules ({}) SELECT {} FROM kxed_cron_schedules WHERE namespace = '{}'",
            columns.join(", "),
            values.join(", "),
            fixture.namespace
        );
        fixture.database.execute_unprepared(&insert).await.unwrap();
    }
}

async fn tidb(fixture: &DatabaseFixture) -> bool {
    if server(fixture) != DbBackend::MySql {
        return false;
    }
    let version = Statement::from_string(DbBackend::MySql, "SELECT VERSION() AS version");
    let row = fixture.database.query_one_raw(version).await.unwrap();
    let version: String = row.unwrap().try_get("", "version").unwrap();
    version.contains("TiDB")
}

/// 与 `list_cron` 同形的一页查询（本声明的 Active 行，`id` 升序，可带 `after`）在服务器上的执行计划文本；先更新统计信息。
async fn list_plan(fixture: &DatabaseFixture, after: Option<CronScheduleId>) -> String {
    let backend = server(fixture);
    let namespace = &fixture.namespace;
    let (kind, name, version) = (Probe::KEY, Probe::NAME, Probe::VERSION);
    let after = after.map_or_else(String::new, |id| format!(" AND id > '{id}'"));
    // TiDB 的聚簇主键能保持 id 顺序，优化器会改走它逐行过滤，存储在 TiDB 上给这条查询带同一个索引提示。
    let hint = if tidb(fixture).await {
        "/*+ USE_INDEX(kxed_cron_schedules, kxed_cron_schedules_declared) */ "
    } else {
        ""
    };
    let query = format!(
        "SELECT {hint}* FROM kxed_cron_schedules WHERE namespace = '{namespace}' AND kind = {kind} AND name = '{name}' AND version = {version} AND state = 0{after} ORDER BY id ASC LIMIT {MAX_CRON_SCHEDULE_PAGE}"
    );
    let analyze = match backend {
        DbBackend::Postgres => "ANALYZE kxed_cron_schedules",
        _ => "ANALYZE TABLE kxed_cron_schedules",
    };
    fixture.database.execute_unprepared(analyze).await.unwrap();
    let explain = Statement::from_string(backend, format!("EXPLAIN {query}"));
    let rows = fixture.database.query_all_raw(explain).await.unwrap();
    // PostgreSQL 的计划在 `QUERY PLAN`，MySQL 的索引在 `key`，TiDB 的在 `access object`。
    let columns = ["QUERY PLAN", "key", "access object", "operator info"];
    let mut lines = Vec::new();
    for row in &rows {
        for column in columns {
            if let Ok(Some(text)) = row.try_get::<Option<String>>("", column) {
                lines.push(text);
            }
        }
    }
    lines.join("\n")
}

/// MySQL 与 TiDB 上按声明列举的首页与翻页均走 `kxed_cron_schedules_declared`；PostgreSQL 在大表规模下的索引选择由万级计划用例核验。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL for MySQL or TiDB"]
async fn mysql_list_cron_reads_through_the_declared_index() {
    let (fixture, _database) = fresh().await;
    assert_eq!(server(&fixture), DbBackend::MySql);
    let host = idle_host(&fixture, 1).await;
    host.service.register_normal::<Neighbour>().unwrap();
    let ids = declare_many(&host.service, 600, probe()).await;
    declare_many(&host.service, 1_800, Neighbour).await;
    share_the_table(&fixture).await;
    assert_eq!(every_plan(&host.service).await, ids);
    for after in [None, Some(ids[MAX_CRON_SCHEDULE_PAGE - 1])] {
        let plan = list_plan(&fixture, after).await;
        assert!(plan.contains("kxed_cron_schedules_declared"), "{plan}");
    }
    host.service.shutdown().await.unwrap();
}

/// 一万个运行期命名计划下，启动对账与按声明列举均翻完全部页、仅取消未声明的 App 计划，并在 `storage_startup_timeout` 内经 `kxed_cron_schedules_declared` 完成。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL for PostgreSQL"]
async fn postgres_ten_thousand_named_plans_reconcile_and_list_within_the_startup_timeout() {
    let (fixture, _database) = fresh().await;
    assert_eq!(server(&fixture), DbBackend::Postgres);
    let idle = idle_host(&fixture, 1).await;
    let mut ids = declare_many(&idle.service, 10_000, probe()).await;
    let service = &idle.service;
    let kept = service.declare_app_cron("kept", yearly(), probe(), 1);
    ids.push(kept.await.unwrap().id());
    let dropped = service.declare_app_cron("dropped", yearly(), probe(), 1);
    let dropped = dropped.await.unwrap().id();
    ids.sort();
    idle.service.shutdown().await.unwrap();
    share_the_table(&fixture).await;

    let config = settings();
    let budget = config.storage_startup_timeout;
    let scheduler = Host::with_settings(Arc::new(fixture.reconnect().await), 2, config).await;
    let declared = [(Probe::NAME, "kept")];
    let reconcile = scheduler.service.retire_undeclared_app_crons(&declared, 1);
    let retired = tokio::time::timeout(budget, reconcile)
        .await
        .expect("reconciliation finishes within tasks.storage.startup_timeout")
        .unwrap();
    assert_eq!(retired, vec![dropped]);
    let listed = tokio::time::timeout(budget, every_plan(&scheduler.service))
        .await
        .expect("listing finishes within tasks.storage.startup_timeout");
    assert_eq!(listed, ids);
    for after in [None, Some(ids[ids.len() / 2])] {
        let plan = list_plan(&fixture, after).await;
        assert!(plan.contains("kxed_cron_schedules_declared"), "{plan}");
    }
    scheduler.service.shutdown().await.unwrap();
}
