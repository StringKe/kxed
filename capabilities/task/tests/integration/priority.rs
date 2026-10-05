use crate::support::{gate, options, wait_for, GateTask};
use kxed_task::{
    CronSchedule, CronScheduleError, InstanceTrigger, NormalTask, TaskContext, TaskMode,
    TaskOptionsError, TaskPriority, TaskService, TaskSettings, TaskSpec, TaskStatus,
};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

static ORDER: Mutex<Vec<u8>> = Mutex::new(Vec::new());

#[derive(Clone, Serialize, Deserialize)]
struct Recorded(u8);

impl TaskSpec for Recorded {
    type Output = ();
    type Error = String;
    const KIND: u16 = 41_301;
    const IDENTITY: &'static str = "test.priority.recorded";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
    const PRIORITY: TaskPriority = TaskPriority::Low;
}

impl NormalTask for Recorded {
    async fn run(self, _context: TaskContext) -> Result<(), String> {
        ORDER.lock().unwrap().push(self.0);
        Ok(())
    }
}

/// 内存模式的就绪队列先出高优先级；未指定时用声明的默认优先级，同级保持提交顺序。
#[tokio::test]
async fn ready_tasks_run_by_priority_then_submission_order() {
    let mut settings = TaskSettings::default();
    settings.running_concurrency = 1;
    settings.graph_per_root_in_flight = 1;
    let service = TaskService::new(settings).unwrap();
    service.register_normal::<GateTask>().unwrap();
    service.register_normal::<Recorded>().unwrap();
    let blocker = GateTask {
        id: 41_301,
        padding: Vec::new(),
        cooperative: false,
    };
    let running = service
        .submit(blocker, InstanceTrigger::Now, options(64))
        .await
        .unwrap();
    wait_for(&running, TaskStatus::Running).await;
    let mut handles = Vec::new();
    for (label, priority) in [
        (1, None),
        (2, Some(TaskPriority::Normal)),
        (3, Some(TaskPriority::High)),
        (4, None),
        (5, Some(TaskPriority::High)),
    ] {
        let mut options = options(64);
        if let Some(priority) = priority {
            options = options.with_priority(priority);
        }
        let handle = service.submit(Recorded(label), InstanceTrigger::Now, options);
        handles.push(handle.await.unwrap());
    }
    gate(41_301).notify_one();
    for handle in &handles {
        handle.result().await.unwrap();
    }
    assert_eq!(*ORDER.lock().unwrap(), [3, 5, 2, 1, 4]);
    service.shutdown().await.unwrap();
}

/// Cron occurrence 不另存优先级，只能用声明的优先级；显式指定其他优先级在调度时就被拒绝。
#[tokio::test]
async fn cron_schedules_reject_a_priority_other_than_the_declaration() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<Recorded>().unwrap();
    let schedule = || CronSchedule::parse("* * * * * * *").unwrap();
    let rejected = service
        .schedule_cron(
            Recorded(0),
            schedule(),
            options(64).with_priority(TaskPriority::High),
        )
        .await;
    assert!(matches!(
        rejected,
        Err(CronScheduleError::InvalidOptions(
            TaskOptionsError::CronPriority
        ))
    ));
    let declared = options(64).with_priority(TaskPriority::Low);
    let accepted = service.schedule_cron(Recorded(0), schedule(), declared);
    accepted.await.unwrap().cancel().await.unwrap();
    service.shutdown().await.unwrap();
}
