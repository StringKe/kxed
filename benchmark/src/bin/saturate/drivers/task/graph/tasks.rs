use kxed::{task, ChildKey, MapContext, MapTask, NormalTask, TaskContext, TaskFuture};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

/// Heavy 的 child 全部被接纳说明 per-root 字节预算没有生效，root 以此失败而不是永远等待被持有的 child。
pub(super) const OVERSUBSCRIBED: &str = "per-root graph bytes admitted every child";

/// root 结束后移除计数，已被取消但仍在退出的 child 查不到就不计，不会污染下一个 root。
static ROOTS: LazyLock<Mutex<HashMap<u64, Arc<RootGauge>>>> = LazyLock::new(Default::default);

#[derive(Default)]
pub(super) struct RootGauge {
    active: AtomicUsize,
    peak: AtomicUsize,
}

impl RootGauge {
    pub(super) fn peak(&self) -> usize {
        self.peak.load(Ordering::Acquire)
    }
}

pub(super) fn track(root: u64) -> Arc<RootGauge> {
    let gauge = Arc::new(RootGauge::default());
    roots().insert(root, gauge.clone());
    gauge
}

pub(super) fn untrack(root: u64) {
    roots().remove(&root);
}

fn roots() -> std::sync::MutexGuard<'static, HashMap<u64, Arc<RootGauge>>> {
    ROOTS.lock().unwrap_or_else(|poison| poison.into_inner())
}

struct Running(Option<Arc<RootGauge>>);

impl Running {
    fn enter(root: u64) -> Self {
        let gauge = roots().get(&root).cloned();
        if let Some(gauge) = &gauge {
            let active = gauge.active.fetch_add(1, Ordering::AcqRel) + 1;
            gauge.peak.fetch_max(active, Ordering::AcqRel);
        }
        Self(gauge)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(gauge) = &self.0 {
            gauge.active.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

#[task(mode = "normal", output = u64, error = String, max_input = 64, max_result = 64)]
pub(super) struct Tiny {
    root: u64,
}

impl NormalTask for Tiny {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<u64, String>> {
        Box::pin(async move {
            let _running = Running::enter(self.root);
            tokio::task::yield_now().await;
            Ok(self.root)
        })
    }
}

/// 每个 child 按载荷加声明结果计入 per-root 字节：2KiB 加 64000 字节让 64MiB 在约第 1016 个时耗尽，早于 1024 个累计上限。
#[task(mode = "normal", output = u64, error = String, max_input = 2_112, max_result = 64_000)]
pub(super) struct Held {
    root: u64,
    padding: Vec<u8>,
}

impl Held {
    pub(super) const PADDING: usize = 2_048;
}

impl NormalTask for Held {
    fn run(self, context: TaskContext) -> TaskFuture<'static, Result<u64, String>> {
        Box::pin(async move {
            let _running = Running::enter(self.root);
            context.cancelled().await;
            Ok(self.padding.len() as u64)
        })
    }
}

#[task(mode = "normal", output = u64, error = String, max_input = 64, max_result = 64_000)]
pub(super) struct Wide {
    hold_ms: u64,
}

impl NormalTask for Wide {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<u64, String>> {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(self.hold_ms)).await;
            Ok(self.hold_ms)
        })
    }
}

#[task(mode = "map", child = Tiny, error = String, max_input = 64, max_result = 512)]
pub(super) struct Fanout {
    pub root: u64,
    pub children: u32,
}

impl MapTask for Fanout {
    type Child = Tiny;

    fn map(self, context: MapContext<Tiny>) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            for index in 0..self.children {
                context
                    .emit(key(index)?, Tiny { root: self.root })
                    .await
                    .map_err(|error| error.to_string())?;
            }
            context.seal().await.map_err(|error| error.to_string())
        })
    }
}

#[task(mode = "map", child = Held, error = String, max_input = 64, max_result = 512)]
pub(super) struct Heavy {
    pub root: u64,
    pub children: u32,
}

impl MapTask for Heavy {
    type Child = Held;

    fn map(self, context: MapContext<Held>) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            for index in 0..self.children {
                let child = Held {
                    root: self.root,
                    padding: vec![7; Held::PADDING],
                };
                context
                    .emit(key(index)?, child)
                    .await
                    .map_err(|error| error.to_string())?;
            }
            Err(OVERSUBSCRIBED.to_owned())
        })
    }
}

#[task(mode = "map", child = Wide, error = String, max_input = 64, max_result = 512)]
pub(super) struct Spread {
    pub hold_ms: u64,
}

impl MapTask for Spread {
    type Child = Wide;

    fn map(self, context: MapContext<Wide>) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            context
                .emit(
                    key(0)?,
                    Wide {
                        hold_ms: self.hold_ms,
                    },
                )
                .await
                .map_err(|error| error.to_string())?;
            context.seal().await.map_err(|error| error.to_string())
        })
    }
}

fn key(index: u32) -> Result<ChildKey, String> {
    ChildKey::new(index.to_string()).map_err(|error| error.to_string())
}
