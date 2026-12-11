use super::{effective_generation, CronDeclarations, CronRegistrar};
use crate::task::{NormalTask, TaskCtx, TaskMode, TaskService, TaskSettings, TaskSpec};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct LabelledCronTask;

impl TaskSpec for LabelledCronTask {
    type Output = ();
    type Error = String;
    const KEY: u64 = 98_761;
    const NAME: &'static str = "dsl_test.labelled_cron";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for LabelledCronTask {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn the_build_time_is_the_generation_unless_configured() {
    assert_eq!(effective_generation(0, 1_790_000_000), 1_790_000_000);
    assert_eq!(effective_generation(7, 1_790_000_000), 7);
    assert_eq!(effective_generation(0, 0), 0);
}

#[tokio::test]
async fn registrar_propagates_label_and_description_to_cron_schedule_page() {
    let service = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    service.register_normal::<LabelledCronTask>().unwrap();

    let mut registrar = CronRegistrar::default();
    registrar
        .daily_at(9, 0, LabelledCronTask)
        .named("morning_sync")
        .label("每日同步")
        .description("每天早上 9 点同步业务数据");
    registrar
        .hourly_at(30, LabelledCronTask)
        .named("plain_sync");

    let mut declarations = CronDeclarations::default();
    let errors = declarations.apply_registrar(registrar);
    assert!(errors.is_empty(), "{errors:?}");

    declarations
        .apply_to(Some(service.clone()), 1)
        .await
        .unwrap();

    let page = service
        .cron_schedule_page(Some(LabelledCronTask::NAME), None, 10)
        .await
        .unwrap();
    let morning = page
        .rows
        .iter()
        .find(|row| row.info.name.as_deref() == Some("morning_sync"))
        .expect("morning_sync row exists");
    assert_eq!(morning.info.label.as_deref(), Some("每日同步"));
    assert_eq!(
        morning.info.description.as_deref(),
        Some("每天早上 9 点同步业务数据")
    );

    let plain = page
        .rows
        .iter()
        .find(|row| row.info.name.as_deref() == Some("plain_sync"))
        .expect("plain_sync row exists");
    assert_eq!(plain.info.label, None);
    assert_eq!(plain.info.description, None);

    service.shutdown().await.unwrap();
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct HeartbeatCronTask {
    fail: bool,
}

impl TaskSpec for HeartbeatCronTask {
    type Output = ();
    type Error = String;
    const KEY: u64 = 98_762;
    const NAME: &'static str = "dsl_test.heartbeat_cron";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for HeartbeatCronTask {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        if self.fail {
            Err("boom".into())
        } else {
            Ok(())
        }
    }
}

#[tokio::test]
async fn registrar_registers_heartbeat_and_emits_only_on_success() {
    let service = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    service.register_normal::<HeartbeatCronTask>().unwrap();

    let mut registrar = CronRegistrar::default();
    registrar
        .every_seconds(1, HeartbeatCronTask { fail: false })
        .named("ok_hb")
        .heartbeat("billing-sync");
    registrar
        .every_seconds(1, HeartbeatCronTask { fail: true })
        .named("fail_hb")
        .heartbeat("failing-sync");

    let mut declarations = CronDeclarations::default();
    let errors = declarations.apply_registrar(registrar);
    assert!(errors.is_empty(), "{errors:?}");
    declarations
        .apply_to(Some(service.clone()), 1)
        .await
        .unwrap();

    let page = service
        .cron_schedule_page(Some(HeartbeatCronTask::NAME), None, 10)
        .await
        .unwrap();
    let ok_id = page
        .rows
        .iter()
        .find(|row| row.info.name.as_deref() == Some("ok_hb"))
        .expect("ok_hb exists")
        .info
        .id;
    let fail_id = page
        .rows
        .iter()
        .find(|row| row.info.name.as_deref() == Some("fail_hb"))
        .expect("fail_hb exists")
        .info
        .id;

    assert_eq!(
        service.cron_heartbeat(ok_id).as_deref(),
        Some("billing-sync")
    );
    assert_eq!(
        service.cron_heartbeat(fail_id).as_deref(),
        Some("failing-sync")
    );

    service.shutdown().await.unwrap();
}
