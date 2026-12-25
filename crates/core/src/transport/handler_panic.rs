use super::reserved::HOOK_SWAP;
use super::slow_poll::HandlerSite;
use futures_util::FutureExt;
use std::cell::Cell;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::{Once, PoisonError};
use std::task::{Context, Poll};

static INSTALL: Once = Once::new();

thread_local! {
    static IN_HANDLER: Cell<bool> = const { Cell::new(false) };
    static LOCATION: Cell<Option<String>> = const { Cell::new(None) };
}

/// host 已捕获并计数用户 handler panic，默认 hook 再把 payload 原文写到 stderr 会绕过日志脱敏。
/// 作用域内的 panic 只记下源码位置交给捕获方，作用域外原样转交之前安装的 hook。
pub fn install_handler_panic_hook() {
    INSTALL.call_once(|| {
        let _serial = HOOK_SWAP.lock().unwrap_or_else(PoisonError::into_inner);
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !IN_HANDLER.try_with(Cell::get).unwrap_or(false) {
                previous(info);
                return;
            }
            let location = info
                .location()
                .map(|at| format!("{}:{}:{}", at.file(), at.line(), at.column()));
            let _ = LOCATION.try_with(|slot| slot.set(location));
        }));
    });
}

/// 在用户 handler 作用域内同步执行 `run`。
pub fn within_handler<R>(run: impl FnOnce() -> R) -> R {
    let outer = IN_HANDLER.replace(true);
    let _scope = HandlerScope {
        outer,
        pending: if outer { None } else { LOCATION.take() },
    };
    run()
}

/// 逐次 poll 与析构都进入 handler 作用域；捕获 panic 的一方必须与 poll、drop 在同一线程。
/// `site` 是慢 poll 的归属：传 `"tcp"` 只有指标标签，传 `("task", name)` 时日志另带出 handler 名字。
pub fn within_handler_future<F: Future>(
    site: impl Into<HandlerSite>,
    future: F,
) -> impl Future<Output = F::Output> {
    HandlerFuture {
        site: site.into(),
        future: Some(future),
    }
}

pin_project_lite::pin_project! {
    /// 在 await 点被丢弃时用户状态的 `Drop` 也是 handler 代码，panic 原文同样不能经默认 hook 外泄。
    struct HandlerFuture<F> {
        site: HandlerSite,
        #[pin]
        future: Option<F>,
    }

    impl<F> PinnedDrop for HandlerFuture<F> {
        fn drop(this: Pin<&mut Self>) {
            let mut future = this.project().future;
            within_handler(|| future.set(None));
        }
    }
}

impl<F: Future> Future for HandlerFuture<F> {
    type Output = F::Output;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<F::Output> {
        let this = self.project();
        let mut future = this.future;
        within_handler(|| {
            let polled = super::slow_poll::timed(this.site, || {
                future
                    .as_mut()
                    .as_pin_mut()
                    .expect("handler future polled after completion")
                    .poll(context)
            });
            if polled.is_ready() {
                future.set(None);
            }
            polled
        })
    }
}

/// 取走本线程最近一次作用域内 panic 的位置，供捕获方写入日志。
pub fn take_handler_panic_location() -> Option<String> {
    LOCATION.try_with(Cell::take).ok().flatten()
}

/// 被兜住的用户回调 panic 只保留源码位置；payload 可能含业务数据，不外传。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CaughtPanic {
    pub location: Option<String>,
}

impl CaughtPanic {
    /// 兜住的每一次 panic 都上报一次；`surface` 与慢 poll 计数的标签一致。
    fn take(surface: &'static str) -> Self {
        let location = take_handler_panic_location();
        crate::report::report_error(|| {
            crate::report::ErrorEvent::new(crate::report::ErrorOrigin::Panic { surface })
                .location(location.as_deref())
        });
        Self { location }
    }
}

/// 在 handler 作用域内执行 `future` 并在同一次 poll 中兜住 panic，供 capability 记入自己的 ERROR 日志。
pub async fn catch_handler_panic<F: Future>(
    site: impl Into<HandlerSite>,
    future: F,
) -> Result<F::Output, CaughtPanic> {
    let site = site.into();
    let surface = site.surface;
    AssertUnwindSafe(within_handler_future(site, future))
        .catch_unwind()
        .await
        .map_err(|_| CaughtPanic::take(surface))
}

/// 同步回调版本的 [`catch_handler_panic`]，上报时 surface 为 `callback`。
pub fn catch_handler_panic_sync<R>(run: impl FnOnce() -> R) -> Result<R, CaughtPanic> {
    std::panic::catch_unwind(AssertUnwindSafe(|| within_handler(run)))
        .map_err(|_| CaughtPanic::take("callback"))
}

/// `pending` 是进入前尚未被捕获方取走的位置：panic 之后的析构也在作用域内进行，正常离开时不能把它清掉。
struct HandlerScope {
    outer: bool,
    pending: Option<String>,
}

impl Drop for HandlerScope {
    fn drop(&mut self) {
        IN_HANDLER.set(self.outer);
        if self.outer {
            return;
        }
        let pending = self.pending.take();
        if std::thread::panicking() {
            // 展开期间的析构也会进入作用域：新记下的位置优先，没有新位置时不能丢掉进入前的位置。
            let recorded = LOCATION.take();
            LOCATION.set(recorded.or(pending));
        } else {
            // 正常离开时，新记下的位置只可能来自 handler 自己捕获的 panic，换回进入前的位置。
            LOCATION.set(pending);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{catch_unwind, AssertUnwindSafe};

    #[test]
    fn a_scoped_panic_leaves_its_location_for_the_catcher_only() {
        install_handler_panic_hook();
        let caught = catch_unwind(AssertUnwindSafe(|| within_handler(|| panic!("scoped"))));
        assert!(caught.is_err());
        let location = take_handler_panic_location().expect("scoped panic location");
        assert!(location.contains("handler_panic.rs"), "{location}");
        assert_eq!(take_handler_panic_location(), None);

        within_handler(|| {
            let inner = catch_unwind(|| within_handler(|| panic!("handled by the handler")));
            assert!(inner.is_err());
        });
        assert_eq!(take_handler_panic_location(), None);
    }

    #[test]
    fn a_caught_panic_carries_only_its_location() {
        install_handler_panic_hook();
        assert_eq!(catch_handler_panic_sync(|| 7), Ok(7));
        let caught =
            catch_handler_panic_sync(|| -> u8 { panic!("caught") }).expect_err("panic is caught");
        let location = caught.location.expect("caught panic location");
        assert!(location.contains("handler_panic.rs"), "{location}");
        assert_eq!(take_handler_panic_location(), None);
    }

    /// 被 await 的 future 在取位置之前就在作用域内析构，析构不能把刚记下的位置清掉。
    #[test]
    fn an_async_caught_panic_keeps_its_location_past_the_scoped_drop() {
        install_handler_panic_hook();
        let mut caught = std::pin::pin!(catch_handler_panic("test", async { panic!("caught") }));
        let mut context = Context::from_waker(std::task::Waker::noop());
        let Poll::Ready(Err(caught)) = caught.as_mut().poll(&mut context) else {
            panic!("the panic is caught on the first poll");
        };
        let location = caught.location.expect("caught panic location");
        assert!(location.contains("handler_panic.rs"), "{location}");
    }

    /// panic 展开途中 future 在作用域内析构，已记下的位置不能被析构清掉。
    #[test]
    fn an_unwinding_drop_in_scope_keeps_the_recorded_location() {
        install_handler_panic_hook();
        let mut future = Box::pin(within_handler_future("test", std::future::pending::<()>()));
        let mut context = Context::from_waker(std::task::Waker::noop());
        assert!(future.as_mut().poll(&mut context).is_pending());
        let caught = catch_unwind(AssertUnwindSafe(move || {
            let _held = future;
            within_handler(|| panic!("setup"));
        }));
        assert!(caught.is_err());
        let location = take_handler_panic_location().expect("location survives the drop");
        assert!(location.contains("handler_panic.rs"), "{location}");
    }

    struct PanicsOnDrop;

    impl Drop for PanicsOnDrop {
        fn drop(&mut self) {
            panic!("state dropped with business data");
        }
    }

    /// 只有作用域内的 panic 会被 hook 记下位置而不转交默认 hook，位置存在即证明析构落在作用域内。
    #[test]
    fn a_handler_future_dropped_at_an_await_point_drops_its_state_in_scope() {
        install_handler_panic_hook();
        let mut future = Box::pin(within_handler_future("test", async {
            let _state = PanicsOnDrop;
            std::future::pending::<()>().await;
        }));
        let mut context = Context::from_waker(std::task::Waker::noop());
        assert!(future.as_mut().poll(&mut context).is_pending());
        let dropped = catch_unwind(AssertUnwindSafe(|| drop(future)));
        assert!(dropped.is_err());
        let location = take_handler_panic_location().expect("dropped state panic location");
        assert!(location.contains("handler_panic.rs"), "{location}");
    }
}
