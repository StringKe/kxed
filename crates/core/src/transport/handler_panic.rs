use super::reserved::HOOK_SWAP;
use std::cell::Cell;
use std::future::Future;
use std::sync::{Once, PoisonError};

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
    let _scope = HandlerScope {
        outer: IN_HANDLER.replace(true),
    };
    run()
}

/// 逐次 poll 都进入 handler 作用域；捕获 panic 的一方必须与 poll 在同一线程。
pub async fn within_handler_future<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    std::future::poll_fn(|context| within_handler(|| future.as_mut().poll(context))).await
}

/// 取走本线程最近一次作用域内 panic 的位置，供捕获方写入日志。
pub fn take_handler_panic_location() -> Option<String> {
    LOCATION.try_with(Cell::take).ok().flatten()
}

struct HandlerScope {
    outer: bool,
}

impl Drop for HandlerScope {
    fn drop(&mut self) {
        IN_HANDLER.set(self.outer);
        // 正常离开最外层作用域时，位置只可能来自 handler 自己捕获的 panic，留着会被后来的捕获方误用。
        if !self.outer && !std::thread::panicking() {
            LOCATION.take();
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
}
