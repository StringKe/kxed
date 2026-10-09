use crate::support::{gate, wait_for, GateTask};
use kxed_task::{
    NormalTask, TaskCtx, TaskMode, TaskPriority, TaskService, TaskSettings, TaskSpec, TaskStatus,
};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

static ORDER: Mutex<Vec<u8>> = Mutex::new(Vec::new());

#[derive(Clone, Serialize, Deserialize)]
struct Recorded(u8);

impl TaskSpec for Recorded {
    type Output = ();
    type Error = String;
    const KEY: u64 = 41_301;
    const IDENTITY: &'static str = "test.priority.recorded";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
    const PRIORITY: TaskPriority = TaskPriority::Low;
}

impl NormalTask for Recorded {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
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
    let running = service.submit(blocker).max_result(64).await.unwrap();
    wait_for(&running, TaskStatus::Running).await;
    let mut handles = Vec::new();
    for (label, priority) in [
        (1, None),
        (2, Some(TaskPriority::Normal)),
        (3, Some(TaskPriority::High)),
        (4, None),
        (5, Some(TaskPriority::High)),
    ] {
        let submit = service.submit(Recorded(label));
        let submit = match priority {
            Some(priority) => submit.priority(priority),
            None => submit,
        };
        handles.push(submit.await.unwrap());
    }
    gate(41_301).open();
    for handle in &handles {
        handle.outcome().await.unwrap();
    }
    assert_eq!(*ORDER.lock().unwrap(), [3, 5, 2, 1, 4]);
    service.shutdown().await.unwrap();
}
