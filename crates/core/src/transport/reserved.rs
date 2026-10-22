use axum::routing::{any, MethodRouter};
use axum::Router;
use std::any::Any;
use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// axum 以 panic 报告路由重复与 layer 冲突。host 组装 Router 时用它把 panic 收成带原文的错误，
/// 只静音当前线程的 panic 输出，其他线程照常输出。
pub fn catch_route_conflict<T>(build: impl FnOnce() -> T) -> Result<T, String> {
    let quiet = QuietPanics::install();
    let built = catch_unwind(AssertUnwindSafe(build));
    drop(quiet);
    built.map_err(|payload| panic_message(payload.as_ref()))
}

pub(crate) fn panic_message(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|message| (*message).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "non-string panic payload".into())
}

/// Router 不能按路径查询，只能与占住全部方法的保留路径 merge 看是否冲突；
/// host 在 plugin transform 之后的最终 graph 上调用它，与 facade 的启动检查一致。
pub fn claims_reserved_http_path(router: &Router) -> bool {
    catch_route_conflict(|| drop(reserved_path_guard().merge(router.clone()))).is_err()
}

async fn reserved_probe() {}

pub(super) fn reserved_methods() -> MethodRouter {
    any(reserved_probe)
        .connect(reserved_probe)
        .delete(reserved_probe)
        .get(reserved_probe)
        .head(reserved_probe)
        .options(reserved_probe)
        .patch(reserved_probe)
        .post(reserved_probe)
        .put(reserved_probe)
        .trace(reserved_probe)
}

fn reserved_path_guard() -> Router {
    super::RESERVED_HTTP_PATHS
        .into_iter()
        .fold(Router::new(), |router, path| {
            router.route(path, reserved_methods())
        })
}

type PanicHook = Box<dyn Fn(&std::panic::PanicHookInfo<'_>) + Sync + Send>;

/// panic hook 是进程全局的：两个线程交错换装时，后恢复的一方会装回对方的静音 hook，
/// 让那个线程此后的 panic 永久静音。换装因此串行，同线程嵌套调用沿用外层的静音。
pub(super) static HOOK_SWAP: Mutex<()> = Mutex::new(());

thread_local! {
    static QUIET: Cell<bool> = const { Cell::new(false) };
}

struct QuietPanics {
    installed: Option<(Arc<PanicHook>, MutexGuard<'static, ()>)>,
}

impl QuietPanics {
    fn install() -> Self {
        if QUIET.get() {
            return Self { installed: None };
        }
        let serial = HOOK_SWAP.lock().unwrap_or_else(PoisonError::into_inner);
        QUIET.set(true);
        let previous = Arc::new(std::panic::take_hook());
        let forwarded = previous.clone();
        let quiet = std::thread::current().id();
        std::panic::set_hook(Box::new(move |info| {
            if std::thread::current().id() != quiet {
                forwarded(info);
            }
        }));
        Self {
            installed: Some((previous, serial)),
        }
    }
}

impl Drop for QuietPanics {
    fn drop(&mut self) {
        let Some((previous, serial)) = self.installed.take() else {
            return;
        };
        // 先丢弃静音 hook 才能独占 Arc，从而原样装回上一个 hook 而不是每次组装都多包一层。
        drop(std::panic::take_hook());
        match Arc::try_unwrap(previous) {
            Ok(hook) => std::panic::set_hook(hook),
            Err(shared) => std::panic::set_hook(Box::new(move |info| shared(info))),
        }
        QUIET.set(false);
        drop(serial);
    }
}

#[cfg(test)]
mod tests {
    use super::{catch_route_conflict, claims_reserved_http_path};
    use axum::routing::{get, post};
    use axum::Router;

    #[test]
    fn every_method_on_a_reserved_path_is_a_claim() {
        for path in super::super::RESERVED_HTTP_PATHS {
            assert!(
                claims_reserved_http_path(&Router::new().route(path, post(|| async {}))),
                "{path}"
            );
        }
        assert!(!claims_reserved_http_path(
            &Router::new().route("/metrics/app", get(|| async {}))
        ));
    }

    #[test]
    fn a_route_conflict_keeps_the_panic_message() {
        let duplicate = catch_route_conflict(|| {
            Router::<()>::new()
                .route("/a", get(|| async {}))
                .route("/a", get(|| async {}))
        });
        let message = duplicate.expect_err("a duplicate route must be caught");
        assert!(message.contains("/a"), "{message}");
        assert_eq!(catch_route_conflict(|| 7), Ok(7));
    }
}
