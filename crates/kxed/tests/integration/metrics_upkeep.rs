//! 计数分配器作用于整个进程，因此单独成一个测试进程。
// GlobalAlloc 是 unsafe trait，计数分配器必须实现它。
#![allow(unsafe_code)]
use kxed::prelude::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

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
        .config(crate::ephemeral::config())
        .start()
        .await
        .expect("start app");
    let histogram = metrics::histogram!("kxed_test_upkeep_seconds");
    let before = LIVE.load(Ordering::Relaxed);
    for _ in 0..SAMPLES {
        histogram.record(1.0);
    }
    let retained = LIVE.load(Ordering::Relaxed).saturating_sub(before);
    // 有界 LocalPrometheusRecorder 满槽即归约进滚动摘要，无抓取写入百万级样本也不能随样本数线性涨内存。
    assert!(
        retained < SAMPLES * 2,
        "histogram samples grew unbounded without a scrape: {retained} bytes for {SAMPLES} samples"
    );
    let metrics = crate::transport_limits::http_get(running.http_addr(), "/metrics", "").await;
    let expected = format!("kxed_test_upkeep_seconds_count {SAMPLES}\n");
    assert!(
        metrics.contains(&expected),
        "global histogram recorder did not aggregate all samples: missing `{expected}`"
    );
    running.shutdown().await.expect("shutdown");
}
