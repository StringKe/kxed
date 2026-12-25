use super::{faketime_image, jump_to};
use crate::server::Server;
use crate::storage_contract::{advance, occurrences, schedule};
use crate::support::{Fixture, admission, claim, until_async};
use kxed_runtime::task::storage::{CronScan, CronStore, TaskClaim, TaskStore};
use std::time::Duration;

const LEASE: Duration = Duration::from_secs(60);

fn leased(owner: u8) -> TaskClaim {
    TaskClaim {
        lease_for: LEASE,
        ..claim(owner)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL and the faketime image of the same server (KXED_TEST_REDIS_FAKETIME_IMAGE or KXED_TEST_VALKEY_FAKETIME_IMAGE)"]
async fn a_backward_jump_neither_takes_over_early_nor_repeats_cron() {
    let server = Server::start(&faketime_image(), &["--maxmemory-policy", "noeviction"]);
    let fixture = Fixture::at(server.url.clone()).await;
    let other = fixture.reconnect().await;
    let now = fixture.store.clock_unix_ms().await.unwrap();
    let record = fixture.store.register_cron(schedule(now)).await.unwrap();
    let next = Some(now + LEASE.as_millis() as i64);
    assert!(
        fixture
            .store
            .advance_cron(advance(&record, next))
            .await
            .unwrap()
    );
    let accepted = other.cron_occurrences(occurrences(&record)).await.unwrap();
    assert_eq!(accepted.len(), 1);
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let held = fixture.store.claim(leased(1)).await.unwrap();
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].admission.id, task.id);
    let held = held[0].lease.unwrap();
    assert!(other.claim(leased(2)).await.unwrap().is_empty());

    // 偏移文件的替换与服务器读取无顺序保证，先观察到后跳才能验证租约。
    let before = other.clock_unix_ms().await.unwrap();
    jump_to(&server, -3_600);
    until_async(async || other.clock_unix_ms().await.unwrap() <= before - 1_800_000).await;
    assert!(other.claim(leased(2)).await.unwrap().is_empty());
    assert!(fixture.store.renew(held, LEASE).await.unwrap());
    assert!(other.claim(leased(2)).await.unwrap().is_empty());
    assert!(!other.advance_cron(advance(&record, next)).await.unwrap());
    let stored = other.get_cron(record.admission.id).await.unwrap().unwrap();
    assert_eq!(stored.next_due_unix_ms, next);
    let scan = CronScan {
        declarations: vec![record.admission.task_type.clone()],
        limit: 1,
        excluded: Vec::new(),
    };
    assert!(other.scan_cron(scan).await.unwrap().schedules.is_empty());
    let recorded = other.cron_occurrences(occurrences(&record)).await.unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].task_id, accepted[0].task_id);

    // 续租后按后跳的服务器时钟计算到期点，越过半个租期仍不能接管。
    let renewed = other.clock_unix_ms().await.unwrap();
    jump_to(&server, -3_570);
    until_async(async || other.clock_unix_ms().await.unwrap() >= renewed + 15_000).await;
    assert!(other.claim(leased(2)).await.unwrap().is_empty());
    jump_to(&server, 120);
    until_async(async || other.clock_unix_ms().await.unwrap() >= before + 120_000).await;
    let taken = other.claim(leased(2)).await.unwrap();
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].admission.id, task.id);
    assert!(taken[0].lease.unwrap().generation > held.generation);
    assert!(!fixture.store.renew(held, LEASE).await.unwrap());
    other.close().await.unwrap();
    fixture.close().await;
}
