//! 计数分配器作用于整个进程，因此单独成一个测试进程。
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
    tokio::time::sleep(Duration::from_secs(7)).await;
    // drain 掉的样本块经 epoch 延迟回收，本线程继续 pin 才会推进 epoch 并真正释放。
    let pin = metrics::histogram!("kxed_test_upkeep_pin_seconds");
    for _ in 0..40_000 {
        pin.record(1.0);
    }
    let retained = LIVE.load(Ordering::Relaxed).saturating_sub(before);
    assert!(
        retained < buffered / 4,
        "histogram samples stayed buffered without a scrape: {retained} of {buffered} bytes"
    );
    running.shutdown().await.expect("shutdown");
}
