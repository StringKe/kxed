use super::fair::GAP;
use super::tests::{admission, store};
use crate::task::storage::TaskStore as _;
use kxed_core::testing::EVENT_LIMIT;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// 接纳洪流稳定之后才开始观察。
const WARM: usize = 300;

/// 启用共享文件模式后，持续接纳洪流下仍周期性让出至少半个 `GAP` 的写闸空闲窗口，使外部写者在 busy handler 退避唤醒时能够取得写锁。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_shared_file_leaves_the_write_gate_free_in_a_continuous_flood() {
    let (store, group, _directory) = store().await;
    group.share_file();
    let (stop, done) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicUsize::new(0)),
    );
    let flood = (0..16)
        .map(|_| {
            let (store, stop, done) = (store.clone(), stop.clone(), done.clone());
            tokio::spawn(async move {
                while !stop.load(Ordering::Acquire) {
                    store.admit(admission(64)).await.unwrap();
                    done.fetch_add(1, Ordering::Relaxed);
                }
            })
        })
        .collect::<Vec<_>>();
    let longest = tokio::task::spawn_blocking(move || {
        let began = Instant::now();
        while done.load(Ordering::Relaxed) < WARM && began.elapsed() < EVENT_LIMIT {
            std::thread::sleep(Duration::from_millis(1));
        }
        let (mut free_since, mut longest) = (None, Duration::ZERO);
        while longest < GAP / 2 && began.elapsed() < EVENT_LIMIT {
            match group.writer.try_lock() {
                Ok(_free) => {
                    let since = *free_since.get_or_insert_with(Instant::now);
                    longest = longest.max(since.elapsed());
                }
                Err(_) => free_since = None,
            }
            std::thread::sleep(Duration::from_micros(50));
        }
        longest
    })
    .await
    .unwrap();
    stop.store(true, Ordering::Release);
    for submitter in flood {
        submitter.await.unwrap();
    }
    assert!(
        longest >= GAP / 2,
        "the write gate was never free for {:?}, longest {longest:?}",
        GAP / 2
    );
}
