//! `task queue update --concurrency` 由命令进程写下，运行中的服务进程跟上：同队列同时执行数收紧到覆盖值，撤销覆盖后放开。

use crate::service::Service;
use crate::support::{cli, until, Workdir};
use kxed::serde_json::Value;

const QUEUE: &str = "narrow";
const TASKS: u64 = 3;

fn limits(service: &Service, field: &str) -> u64 {
    service.get_json("/smoke/limits")[field]
        .as_u64()
        .expect("counter")
}

fn concurrency(service: &Service) -> Value {
    service.get_json(&format!("/smoke/queues/{QUEUE}"))["concurrency"].clone()
}

#[test]
fn queue_concurrency_updated_by_another_process_narrows_a_running_service() {
    let work = Workdir::create();
    let service = Service::start(&work, &[], &[]);

    let update = cli(
        &work,
        &[
            "task",
            "queue",
            "update",
            QUEUE,
            "--concurrency",
            "1",
            "--json",
        ],
    );
    update.expect_code(0);
    assert_eq!(update.json()["concurrency"], 1, "{update}");
    until("the running service follows the override", || {
        concurrency(&service) == 1
    });

    for order in 0..TASKS {
        service.post(&format!("/smoke/narrow/{order}"), 202);
    }
    until("one Narrow holds the only slot", || {
        limits(&service, "running") == 1
    });
    // 另一个队列后提交的 Task 先跑完，说明 dispatcher 已经轮过 narrow 队列的剩余记录。
    service.remind(1);
    until("the other queue ran", || service.reminded() == 1);
    assert_eq!(limits(&service, "running"), 1);
    assert_eq!(limits(&service, "peak"), 1);

    cli(
        &work,
        &["task", "queue", "update", QUEUE, "--reset-concurrency"],
    )
    .expect_code(0);
    until(
        "every queued Narrow starts once the override is gone",
        || limits(&service, "running") == TASKS,
    );
    service.post("/smoke/gate/open", 204);
    until("every Narrow finished", || {
        limits(&service, "finished") == TASKS
    });
    assert_eq!(limits(&service, "peak"), TASKS);
    service.stop();
}
