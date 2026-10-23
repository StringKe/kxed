//! 共用一份 Task 存储的两个服务进程：维护状态与队列暂停只用一条命令写一次，两个进程都跟上；
//! 重试缺死信的声明在 `config check` 与 `serve` 下给出同一条告警。
//! 两进程场景在 SQLite 文件库上随 gate 运行，`redis_` 版本在 `task-kv` 轮次的专用 Redis 与 Valkey 上运行。

use crate::service::{request, Service};
use crate::support::{cli, until, Workdir};
use std::time::Duration;

/// 缺省 `tasks.storage.poll_interval`（100ms）的 5 倍：运行中写下的暂停在这之后两个进程都已读回。
const APPLIED: Duration = Duration::from_millis(500);
const UNRETAINED: &str = "these Tasks declare retry without dead_letter";

fn two_services(work: &Workdir) -> (Service, Service) {
    let first = Service::start(work, &[], &[]);
    let second = Service::start_at(work, &work.path().join("addr-2.json"), &[], &[]);
    assert_ne!(first.addrs.pid, second.addrs.pid);
    (first, second)
}

fn until_every(services: &[&Service], what: &str, path: &str, expected: u16) {
    for (index, service) in services.iter().enumerate() {
        until(&format!("process {index} {what}"), || {
            service.status(path) == expected
        });
    }
}

fn down_and_up(work: &Workdir) {
    let (first, second) = two_services(work);
    let both = [&first, &second];
    until_every(&both, "serves", "/hi", 200);

    let down = cli(work, &["down", "--force", "--secret", "--json"]);
    down.expect_code(0);
    let bypass = down.json()["bypass"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(bypass.starts_with("/_kxed/maintenance/"), "{down}");
    until_every(&both, "enters maintenance", "/hi", 503);
    for service in both {
        let management = service.addrs.management.expect("management listener");
        assert_eq!(request(management, "GET", "/readyz").unwrap().0, 200);
    }

    cli(work, &["up"]).expect_code(0);
    until_every(&both, "leaves maintenance", "/hi", 200);
    first.stop();
    second.stop();
}

/// 另一个队列的 `Remind` 后提交却先跑完，是两边都没有开始执行 `Settle` 的因果见证；一条 `resume` 让两边都恢复领取。
fn held_until_resumed(work: &Workdir, first: Service, second: Service) {
    let held = [first.settle(1), second.settle(2)];
    first.remind(1);
    second.remind(2);
    until("both reminders ran", || {
        first.reminded() + second.reminded() == 2
    });
    assert_eq!(first.settled() + second.settled(), 0);
    for id in &held {
        let shown = cli(work, &["task", "show", id, "--json"]);
        shown.expect_code(0);
        assert_eq!(shown.json()["status"], "queued", "{shown}");
    }

    cli(work, &["task", "queue", "resume", "default"]).expect_code(0);
    until("both settlements ran", || {
        first.settled() + second.settled() == 2
    });
    first.stop();
    second.stop();
}

/// 暂停先于两个进程启动写下。
fn paused_before_start(work: &Workdir) {
    cli(work, &["task", "queue", "pause", "default"]).expect_code(0);
    let (first, second) = two_services(work);
    held_until_resumed(work, first, second);
}

/// 两个进程都在运行时由命令写下暂停，过几个轮询间隔后再提交。
fn paused_while_running(work: &Workdir) {
    let (first, second) = two_services(work);
    until_every(&[&first, &second], "serves", "/hi", 200);
    cli(work, &["task", "queue", "pause", "default"]).expect_code(0);
    std::thread::sleep(APPLIED);
    held_until_resumed(work, first, second);
}

#[test]
fn down_and_up_in_one_place_switch_every_process_sharing_the_storage() {
    down_and_up(&Workdir::create());
}

#[test]
fn a_queue_paused_by_one_command_holds_in_every_process_until_resumed() {
    paused_before_start(&Workdir::create());
}

#[test]
fn a_queue_paused_while_both_processes_run_holds_in_both_after_a_poll_interval() {
    paused_while_running(&Workdir::create());
}

#[cfg(feature = "task-redis")]
#[test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL (task-kv round)"]
fn redis_down_and_up_in_one_place_switch_every_process_sharing_the_storage() {
    down_and_up(&Workdir::on_redis());
}

#[cfg(feature = "task-redis")]
#[test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL (task-kv round)"]
fn redis_a_queue_paused_by_one_command_holds_in_every_process_until_resumed() {
    paused_before_start(&Workdir::on_redis());
}

#[cfg(feature = "task-redis")]
#[test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL (task-kv round)"]
fn redis_a_queue_paused_while_both_processes_run_holds_in_both_after_a_poll_interval() {
    paused_while_running(&Workdir::on_redis());
}

/// 同一份声明在预检与服务启动时给出同一条告警，点名同一个 Task。
#[test]
fn a_retried_task_without_dead_letter_warns_in_the_check_and_at_start() {
    let work = Workdir::create();
    let checked = cli(&work, &["config", "check"]);
    checked.expect_code(0);
    let warned = |log: &str| {
        log.lines()
            .find(|line| line.contains(UNRETAINED))
            .map(|line| line.contains("Remind") && !line.contains("Settle"))
    };
    assert_eq!(warned(&checked.stderr), Some(true), "{checked}");

    let service = Service::start(&work, &[], &[]);
    let output = service.process.output();
    assert_eq!(warned(&output), Some(true), "{output}");
    service.stop();
}
