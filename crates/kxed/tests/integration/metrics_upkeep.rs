//! 计数分配器作用于整个进程，因此单独成一个测试进程。
// GlobalAlloc 是 unsafe trait，计数分配器必须实现它。
#![allow(unsafe_code)]
use kxed::prelude::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const SAMPLES: usize = 1 << 21;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn histogram_samples_are_drained_without_a_metrics_scrape() {
    let running = App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().expect("runtime config"))
        .start()
        .await
        .expect("start app");
    let histogram = metrics::histogram!("kxed_test_upkeep_seconds");
    let before = LIVE.load(Ordering::Relaxed);
    for _ in 0..SAMPLES {
        histogram.record(1.0);
    }
    let buffered = LIVE.load(Ordering::Relaxed).saturating_sub(before);
    assert!(
        buffered >= SAMPLES * 4,
        "samples were not buffered: {buffered} bytes"
    );
    // upkeep 每 5s 一次，首次 drain 耗时随样本数与负载增长；drain 掉的块经 epoch 延迟回收，本线程持续 pin 才会推进 epoch 并释放。
    let pin = metrics::histogram!("kxed_test_upkeep_pin_seconds");
    let deadline = std::time::Instant::now() + kxed::testing::EVENT_LIMIT;
    let retained = loop {
        for _ in 0..1024 {
            pin.record(1.0);
        }
        let retained = LIVE.load(Ordering::Relaxed).saturating_sub(before);
        if retained < buffered / 4 || std::time::Instant::now() >= deadline {
            break retained;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert!(
        retained < buffered / 4,
        "histogram samples stayed buffered without a scrape for {:?}: {retained} of {buffered} bytes",
        kxed::testing::EVENT_LIMIT
    );
    running.shutdown().await.expect("shutdown");
}
