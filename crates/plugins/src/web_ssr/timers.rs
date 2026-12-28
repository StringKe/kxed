use parking_lot::Mutex;
use rquickjs::prelude::{Func, Opt};
use rquickjs::{Ctx, Function, Result, Value};
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// 单次请求受控定时器的取消句柄：请求完成或超时时立即取消全部剩余定时器。
#[derive(Clone, Default)]
pub struct TimerGuard {
    cancelled: Arc<AtomicBool>,
    notify: Arc<Notify>,
    active_ids: Arc<Mutex<HashSet<u64>>>,
    next_id: Arc<AtomicU64>,
}

impl TimerGuard {
    pub fn new() -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            notify: Arc::new(Notify::new()),
            active_ids: Arc::new(Mutex::new(HashSet::new())),
            next_id: Arc::new(AtomicU64::new(1)),
        }
    }

    pub fn cancel_all(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.active_ids.lock().clear();
        self.notify.notify_waiters();
    }

    pub async fn wait_cancelled(&self) {
        if self.cancelled.load(Ordering::Acquire) {
            return;
        }
        self.notify.notified().await;
    }

    fn allocate_id(&self) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.active_ids.lock().insert(id);
        id
    }

    fn clear_id(&self, id: u64) {
        self.active_ids.lock().remove(&id);
    }

    pub fn has_active(&self) -> bool {
        !self.active_ids.lock().is_empty()
    }

    fn is_live(&self, id: u64) -> bool {
        !self.cancelled.load(Ordering::Acquire) && self.active_ids.lock().contains(&id)
    }
}

pub(crate) fn install_controlled_timers<'js>(
    ctx: &Ctx<'js>,
    guard: TimerGuard,
    deadline: Instant,
) -> Result<()> {
    let globals = ctx.globals();

    let g_timeout = guard.clone();
    globals.set(
        "setTimeout",
        Func::from(
            move |ctx: Ctx<'js>, cb: Function<'js>, delay: Opt<f64>| -> Result<u64> {
                let ms = delay.0.unwrap_or(0.0).clamp(0.0, 60_000.0) as u64;
                schedule_timer(
                    &ctx,
                    &g_timeout,
                    cb,
                    Duration::from_millis(ms),
                    false,
                    deadline,
                )
            },
        ),
    )?;

    let g_interval = guard.clone();
    globals.set(
        "setInterval",
        Func::from(
            move |ctx: Ctx<'js>, cb: Function<'js>, delay: Opt<f64>| -> Result<u64> {
                let ms = delay.0.unwrap_or(0.0).clamp(4.0, 60_000.0) as u64;
                schedule_timer(
                    &ctx,
                    &g_interval,
                    cb,
                    Duration::from_millis(ms),
                    true,
                    deadline,
                )
            },
        ),
    )?;

    let g_immediate = guard.clone();
    globals.set(
        "setImmediate",
        Func::from(move |ctx: Ctx<'js>, cb: Function<'js>| -> Result<u64> {
            schedule_timer(&ctx, &g_immediate, cb, Duration::ZERO, false, deadline)
        }),
    )?;

    for clear_name in ["clearTimeout", "clearInterval", "clearImmediate"] {
        let g_clear = guard.clone();
        globals.set(
            clear_name,
            // 浏览器与 Node 对任何非法 id 都是空操作；这里一抛错，常见的
            // `onCleanup(() => clearInterval(ticker))` 会让未启动的 ticker 卡死整次渲染。
            Func::from(move |id: Opt<Value<'js>>| -> Result<()> {
                if let Some(id) =
                    id.0.and_then(|v| v.as_number())
                        .filter(|v| v.is_finite() && *v >= 0.0)
                {
                    g_clear.clear_id(id as u64);
                }
                Ok(())
            }),
        )?;
    }

    globals.set(
        "queueMicrotask",
        Func::from(|cb: Function<'js>| -> Result<()> { cb.defer::<()>(()) }),
    )?;
    Ok(())
}

fn schedule_timer<'js>(
    ctx: &Ctx<'js>,
    guard: &TimerGuard,
    cb: Function<'js>,
    delay: Duration,
    repeating: bool,
    deadline: Instant,
) -> Result<u64> {
    if guard.cancelled.load(Ordering::Acquire) {
        return Ok(0);
    }
    let id = guard.allocate_id();
    let guard_cloned = guard.clone();
    let target = (Instant::now() + delay).min(deadline);
    ctx.spawn(async move {
        let mut next_at = target;
        loop {
            let now = Instant::now();
            if now >= deadline || !guard_cloned.is_live(id) {
                guard_cloned.clear_id(id);
                return;
            }
            let wait = next_at.saturating_duration_since(now);
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = guard_cloned.notify.notified() => {
                    guard_cloned.clear_id(id);
                    return;
                }
            }
            if !guard_cloned.is_live(id) || Instant::now() >= deadline {
                guard_cloned.clear_id(id);
                return;
            }
            let _ = cb.call::<_, ()>(());
            if !repeating {
                guard_cloned.clear_id(id);
                return;
            }
            next_at = (Instant::now() + delay.max(Duration::from_millis(4))).min(deadline);
        }
    });
    Ok(id)
}
