use crate::task::{
    CronLookupError, CronSchedule, CronScheduleId, NormalTask, ParseCronScheduleIdError, TaskCtx,
    TaskMode, TaskService, TaskSettings, TaskSpec,
};
use kxed_core::testing::EVENT_LIMIT;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

static MEM_RUNS: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct MemPauseProbe;

impl TaskSpec for MemPauseProbe {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_611;
    const NAME: &'static str = "test.cron.pause.mem";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for MemPauseProbe {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        MEM_RUNS.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

async fn wait_until(mut ready: impl FnMut() -> bool) {
    let wait = async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(EVENT_LIMIT, wait)
        .await
        .expect("condition did not become true before timeout");
}

#[tokio::test]
async fn memory_cron_pause_blocks_execution_until_resumed_and_rejects_invalid_ids() {
    MEM_RUNS.store(0, Ordering::SeqCst);
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<MemPauseProbe>().unwrap();

    let handle = service
        .schedule_cron(CronSchedule::every_seconds(1).unwrap(), MemPauseProbe)
        .await
        .unwrap();
    let id = handle.id();
    let id_text = id.to_string();

    service.pause_cron(id).await.unwrap();
    let listed = service
        .cron_schedules::<MemPauseProbe>(None, 10)
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].paused);
    let page = service
        .cron_schedule_page(Some(MemPauseProbe::NAME), None, 10)
        .await
        .unwrap();
    assert_eq!(page.rows.len(), 1);
    assert!(page.rows[0].info.paused);

    // 暂停生效前若恰好跨越整秒边界可能已接纳 1 次，以暂停生效并稳定后的计数为基线验证暂停期间零新增触发。
    tokio::time::sleep(Duration::from_millis(50)).await;
    let paused_runs = MEM_RUNS.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(1_300)).await;
    assert_eq!(MEM_RUNS.load(Ordering::SeqCst), paused_runs);

    service.resume_cron(&id_text).await.unwrap();
    let listed = service
        .cron_schedules::<MemPauseProbe>(None, 10)
        .await
        .unwrap();
    assert!(!listed[0].paused);
    let page = service
        .cron_schedule_page(Some(MemPauseProbe::NAME), None, 10)
        .await
        .unwrap();
    assert!(!page.rows[0].info.paused);

    wait_until(|| MEM_RUNS.load(Ordering::SeqCst) > paused_runs).await;

    assert_eq!(
        service.pause_cron("not-a-schedule").await,
        Err(CronLookupError::InvalidId(ParseCronScheduleIdError))
    );
    assert_eq!(
        service.resume_cron("not-a-schedule").await,
        Err(CronLookupError::InvalidId(ParseCronScheduleIdError))
    );
    let unknown = CronScheduleId::from_bytes([7; 16]);
    assert_eq!(
        service.pause_cron(unknown).await,
        Err(CronLookupError::NotFound)
    );
    assert_eq!(
        service.resume_cron(unknown).await,
        Err(CronLookupError::NotFound)
    );

    handle.cancel().await.unwrap();
    assert_eq!(service.pause_cron(id).await, Err(CronLookupError::NotFound));
    assert_eq!(
        service.resume_cron(id).await,
        Err(CronLookupError::NotFound)
    );

    service.shutdown().await.unwrap();
}

#[cfg(feature = "task-sqlite")]
mod sqlite_tests {
    use super::*;
    use crate::task::storage::{SqlTaskStore, SqlTaskStoreConfig};

    static SQL_RUNS: AtomicUsize = AtomicUsize::new(0);

    #[derive(Clone, serde::Serialize, serde::Deserialize)]
    struct SqlPauseProbe;

    impl TaskSpec for SqlPauseProbe {
        type Output = ();
        type Error = String;
        const KEY: u64 = 44_612;
        const NAME: &'static str = "test.cron.pause.sql";
        const MODE: TaskMode = TaskMode::Normal;
        const MAX_ENCODED_INPUT_BYTES: usize = 64;
        const MAX_ENCODED_RESULT_BYTES: usize = 128;
    }

    impl NormalTask for SqlPauseProbe {
        async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
            SQL_RUNS.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    async fn open_sqlite(
        config: &SqlTaskStoreConfig,
        scheduling_enabled: bool,
    ) -> (TaskService, SqlTaskStore) {
        let store = SqlTaskStore::connect(config).await.unwrap();
        let settings = TaskSettings {
            scheduling_enabled,
            ..TaskSettings::default()
        };
        let service = TaskService::with_sql_storage(settings, Default::default(), store.clone())
            .await
            .unwrap();
        service.register_normal::<SqlPauseProbe>().unwrap();
        (service, store)
    }

    #[tokio::test]
    async fn sqlite_cron_pause_syncs_across_services_and_blocks_until_resumed() {
        SQL_RUNS.store(0, Ordering::SeqCst);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("cron_pause.sqlite");
        let config = SqlTaskStoreConfig {
            url: format!("sqlite://{}?mode=rwc", file.display()).into(),
            ..SqlTaskStoreConfig::default()
        };
        let (scheduler, scheduler_store) = open_sqlite(&config, true).await;
        let (controller, controller_store) = open_sqlite(&config, false).await;

        let handle = scheduler
            .schedule_cron(CronSchedule::every_seconds(1).unwrap(), SqlPauseProbe)
            .await
            .unwrap();
        let id = handle.id();

        // 从另一个只作控制的节点写入暂停控制行，列表同步读取后可见，调度节点同步后跳过触发。
        controller.pause_cron(id).await.unwrap();
        wait_until(|| scheduler.inner.runtime.cron.is_paused(id)).await;

        let listed = scheduler
            .cron_schedules::<SqlPauseProbe>(None, 10)
            .await
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert!(listed[0].paused);
        let page = controller
            .cron_schedule_page(Some(SqlPauseProbe::NAME), None, 10)
            .await
            .unwrap();
        assert_eq!(page.rows.len(), 1);
        assert!(page.rows[0].info.paused);

        // 暂停生效前若恰好跨越整秒边界可能已接纳 1 次，等暂停前已接纳任务落定后验证暂停期间零新增触发。
        tokio::time::sleep(Duration::from_millis(150)).await;
        let paused_runs = SQL_RUNS.load(Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(1_300)).await;
        assert_eq!(SQL_RUNS.load(Ordering::SeqCst), paused_runs);

        controller.resume_cron(&id.to_string()).await.unwrap();
        let listed = scheduler
            .cron_schedules::<SqlPauseProbe>(None, 10)
            .await
            .unwrap();
        assert!(!listed[0].paused);
        let page = controller
            .cron_schedule_page(Some(SqlPauseProbe::NAME), None, 10)
            .await
            .unwrap();
        assert!(!page.rows[0].info.paused);

        wait_until(|| SQL_RUNS.load(Ordering::SeqCst) > paused_runs).await;

        assert_eq!(
            controller.pause_cron("bad-id").await,
            Err(CronLookupError::InvalidId(ParseCronScheduleIdError))
        );
        let unknown = CronScheduleId::from_bytes([8; 16]);
        assert_eq!(
            controller.pause_cron(unknown).await,
            Err(CronLookupError::NotFound)
        );
        assert_eq!(
            controller.resume_cron(unknown).await,
            Err(CronLookupError::NotFound)
        );

        handle.cancel().await.unwrap();
        assert_eq!(
            controller.pause_cron(id).await,
            Err(CronLookupError::NotFound)
        );
        assert_eq!(
            controller.resume_cron(id).await,
            Err(CronLookupError::NotFound)
        );

        controller.shutdown().await.unwrap();
        scheduler.shutdown().await.unwrap();
        controller_store.close().await.unwrap();
        scheduler_store.close().await.unwrap();
    }
}
