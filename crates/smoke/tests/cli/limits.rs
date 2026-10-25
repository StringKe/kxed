//! 共用一份存储的两个服务进程合计遵守 Task 限额：`global_concurrency = 1` 同时只执行一条，`rate = "2/1h"` 一个窗口只开始 2 条。

use crate::service::Service;
use crate::support::{until, Workdir};
use kxed::serde_json::Value;

const PER_PROCESS: u64 = 3;
/// `Metered` 的 `rate = "2/1h"` 每窗口条数；窗口远长于用例，整个用例都在第一个窗口里。
const RATE: u64 = 2;

fn spans(service: &Service) -> Vec<(u64, u64)> {
    let report = service.get_json("/smoke/limits");
    let spans = report["spans"].as_array().expect("spans");
    spans
        .iter()
        .map(|span| (micros(&span[0]), micros(&span[1])))
        .collect()
}

fn micros(value: &Value) -> u64 {
    value.as_u64().expect("microseconds")
}

fn metered(service: &Service) -> u64 {
    service.get_json("/smoke/limits")["metered"]
        .as_u64()
        .expect("metered count")
}

#[test]
fn global_concurrency_limits_two_processes_to_one_execution_at_a_time() {
    let work = Workdir::create();
    let first = Service::start(&work, &[], &[]);
    let second = Service::start_at(&work, &work.path().join("addr-2.json"), &[], &[]);
    for order in 0..PER_PROCESS {
        first.post(&format!("/smoke/serial/{order}"), 202);
        second.post(&format!("/smoke/serial/{}", PER_PROCESS + order), 202);
    }
    until("every execution finished", || {
        spans(&first).len() + spans(&second).len() == 2 * PER_PROCESS as usize
    });

    let mut all = spans(&first);
    all.extend(spans(&second));
    all.sort_unstable();
    for pair in all.windows(2) {
        assert!(
            pair[0].1 <= pair[1].0,
            "executions overlap: {:?} then {:?} in {all:?}",
            pair[0],
            pair[1]
        );
    }
    first.stop();
    second.stop();
}

#[test]
fn rate_limits_two_processes_to_one_window_quota_in_total() {
    let work = Workdir::create();
    let first = Service::start(&work, &[], &[]);
    let second = Service::start_at(&work, &work.path().join("addr-2.json"), &[], &[]);
    for order in 0..PER_PROCESS {
        first.post(&format!("/smoke/metered/{order}"), 202);
        second.post(&format!("/smoke/metered/{}", PER_PROCESS + order), 202);
    }
    until("the window quota is used up", || {
        metered(&first) + metered(&second) >= RATE
    });

    // 每个进程都执行过一条额度用完后提交的 Settle。它与 Metered 同在 default 队列，SQL 与 Redis 都在领到它的同一次领取里
    // 按余量尝试过 Metered，限额失效时多出的 Metered 已在那次领取中被领走；只等已提交的都执行完再补交，在途不超过两条。
    let mut submitted = 0;
    until(
        "each process ran a Settle submitted after the window quota was used up",
        || {
            let (one, two) = (first.settled(), second.settled());
            if one + two == submitted {
                for (service, settled) in [(&first, one), (&second, two)] {
                    if settled == 0 {
                        service.settle(submitted);
                        submitted += 1;
                    }
                }
            }
            one > 0 && two > 0
        },
    );
    let (one, two) = (metered(&first), metered(&second));
    assert_eq!(
        one + two,
        RATE,
        "two processes started {one} + {two} Metered within one window of rate {RATE}/1h"
    );
    first.stop();
    second.stop();
}
