//! `global_concurrency = 1` 的 Task 在共用一份存储的两个服务进程里合计同时只执行一条。

use crate::service::Service;
use crate::support::{until, Workdir};
use kxed::serde_json::Value;

const PER_PROCESS: u64 = 3;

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
