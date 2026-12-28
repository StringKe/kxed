use super::{DispatchFuture, DispatchRemoteError};
use crate::server::Runtime;
use bytes::Bytes;
use futures_util::FutureExt;
use kxed_runtime::fabric::AskHandlerError;
use std::future::{Future, poll_fn};
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::Weak;
use std::task::{Context, Poll};

/// 执行侧的 dispatch handler：poll 与析构都在 handler 作用域内兜住 panic 并计数。
/// 调用方取消、执行侧超时与停机都会在 await 点丢弃它，析构 panic 不能展开进 Fabric 的执行任务。
pub(in crate::mailbox) struct ContainedDispatch {
    future: Option<DispatchFuture>,
    runtime: Weak<Runtime>,
    name: &'static str,
}

impl ContainedDispatch {
    pub(crate) fn new(future: DispatchFuture, runtime: Weak<Runtime>, name: &'static str) -> Self {
        Self {
            future: Some(future),
            runtime,
            name,
        }
    }

    fn panicked(&self) {
        if let Some(runtime) = self.runtime.upgrade() {
            runtime.handler_panicked("dispatch", self.name, None);
        }
    }

    fn discard(&mut self) -> bool {
        let Some(future) = self.future.take() else {
            return false;
        };
        std::panic::catch_unwind(AssertUnwindSafe(|| {
            kxed_core::within_handler(|| drop(future))
        }))
        .is_err()
    }
}

impl Future for ContainedDispatch {
    type Output = Result<Bytes, AskHandlerError>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let future = self
            .future
            .as_mut()
            .expect("dispatch future polled after completion");
        let polled = std::panic::catch_unwind(AssertUnwindSafe(|| {
            kxed_core::within_handler(|| future.poll_unpin(context))
        }));
        let output = match polled {
            Ok(Poll::Pending) => return Poll::Pending,
            Ok(Poll::Ready(output)) => {
                if self.discard() {
                    self.panicked();
                }
                output
            }
            Err(_) => {
                self.discard();
                self.panicked();
                Err(AskHandlerError::from(Bytes::from_static(
                    kxed_runtime::fabric::HANDLER_PANIC_PAYLOAD,
                )))
            }
        };
        Poll::Ready(output)
    }
}

impl Drop for ContainedDispatch {
    fn drop(&mut self) {
        if self.discard() {
            self.panicked();
        }
    }
}

/// 本机业务 future 的借用守卫：调用方在挂起点被丢弃时由它的 Drop 析构业务 future。
/// 调用方须在 await 本函数返回值的语句之前 `let` 出 `pin!(Some(..))`，守卫才先于它析构。
struct LocalExecution<'a, F> {
    runtime: &'a Runtime,
    identity: &'static str,
    future: Pin<&'a mut Option<F>>,
}

impl<F> LocalExecution<'_, F> {
    fn discard(&mut self) {
        if drop_in_handler_scope(self.future.as_mut()).is_err() {
            self.runtime
                .handler_panicked("dispatch", self.identity, None);
        }
    }
}

impl<F> Drop for LocalExecution<'_, F> {
    fn drop(&mut self) {
        self.discard();
    }
}

/// 业务 future 由调用方就地 pin，这里只持有引用，不在每层 async 状态机里各存一份。
/// 每个出口都在这里析构它：超时丢弃的用户状态同样是 handler 代码，析构 panic 不能留给调用方。
pub(super) fn run_local_until<'a, F>(
    runtime: &'a Runtime,
    identity: &'static str,
    future: Pin<&'a mut Option<F>>,
    deadline: tokio::time::Instant,
) -> impl Future<Output = Result<F::Output, DispatchRemoteError>> + 'a
where
    F: Future + 'a,
{
    let mut execution = LocalExecution {
        runtime,
        identity,
        future,
    };
    let mut expiry: Option<Pin<Box<tokio::time::Sleep>>> = None;
    poll_fn(move |context| {
        // 每次 poll 先看期限：已过期但就绪的调用不能继续副作用。
        if tokio::time::Instant::now() >= deadline {
            execution.discard();
            return Poll::Ready(Err(DispatchRemoteError::Timeout));
        }
        // 远端执行进程把 panic 收成 500；本机调用同样收口，不能让 panic 穿出到调用方的连接任务。
        let polled = std::panic::catch_unwind(AssertUnwindSafe(|| {
            kxed_core::within_handler(|| {
                execution
                    .future
                    .as_mut()
                    .as_pin_mut()
                    .expect("local dispatch polled after completion")
                    .poll(context)
            })
        }));
        match polled {
            Ok(Poll::Ready(output)) => {
                execution.discard();
                return Poll::Ready(Ok(output));
            }
            Ok(Poll::Pending) => {}
            Err(_) => {
                let _ = drop_in_handler_scope(execution.future.as_mut());
                runtime.handler_panicked("dispatch", identity, None);
                return Poll::Ready(Err(DispatchRemoteError::HandlerPanic));
            }
        }
        // 首次挂起才登记计时器，首个 poll 就完成的调用不触碰 timer driver。
        let expiry = expiry.get_or_insert_with(|| Box::pin(tokio::time::sleep_until(deadline)));
        if expiry.as_mut().poll(context).is_pending() {
            return Poll::Pending;
        }
        execution.discard();
        Poll::Ready(Err(DispatchRemoteError::Timeout))
    })
}

fn drop_in_handler_scope<F>(mut future: Pin<&mut Option<F>>) -> std::thread::Result<()> {
    std::panic::catch_unwind(AssertUnwindSafe(|| {
        kxed_core::within_handler(|| future.set(None))
    }))
}
