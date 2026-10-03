use super::dispatch::DispatchRemoteError;
use super::DispatchFut;
use crate::{AskHandlerError, Bytes, Runtime};
use futures_util::FutureExt;
use std::future::{poll_fn, Future};
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::Weak;
use std::task::{Context, Poll};

/// 执行侧的 dispatch handler：poll 与析构都在 handler 作用域内兜住 panic 并计数。
/// 调用方取消、执行侧超时与停机都会在 await 点丢弃它，析构 panic 不能展开进 Fabric 的执行任务。
pub(super) struct ContainedDispatch {
    future: Option<DispatchFut>,
    runtime: Weak<Runtime>,
    name: &'static str,
}

impl ContainedDispatch {
    pub(super) fn new(future: DispatchFut, runtime: Weak<Runtime>, name: &'static str) -> Self {
        Self {
            future: Some(future),
            runtime,
            name,
        }
    }

    fn panicked(&self) {
        if let Some(runtime) = self.runtime.upgrade() {
            runtime.handler_panicked("dispatch", self.name);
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
                    kxed_fabric::HANDLER_PANIC_PAYLOAD,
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

/// 业务 future 由调用方就地 pin，这里只持有引用，不在每层 async 状态机里各存一份。
/// 每个出口都在这里析构它：超时丢弃的用户状态同样是 handler 代码，析构 panic 不能留给调用方。
pub(super) fn run_local_until<'a, F>(
    runtime: &'a Runtime,
    identity: &'static str,
    mut future: Pin<&'a mut Option<F>>,
    deadline: tokio::time::Instant,
) -> impl Future<Output = Result<F::Output, DispatchRemoteError>> + 'a
where
    F: Future + 'a,
{
    let mut expiry: Option<Pin<Box<tokio::time::Sleep>>> = None;
    poll_fn(move |context| {
        // 每次 poll 先看期限：已过期但就绪的调用不能继续副作用。
        if tokio::time::Instant::now() >= deadline {
            discard_local(runtime, identity, future.as_mut());
            return Poll::Ready(Err(DispatchRemoteError::Timeout));
        }
        // 远端执行进程把 panic 收成 500；本机调用同样收口，不能打穿调用方的连接任务。
        let polled = std::panic::catch_unwind(AssertUnwindSafe(|| {
            kxed_core::within_handler(|| {
                future
                    .as_mut()
                    .as_pin_mut()
                    .expect("local dispatch polled after completion")
                    .poll(context)
            })
        }));
        match polled {
            Ok(Poll::Ready(output)) => {
                discard_local(runtime, identity, future.as_mut());
                return Poll::Ready(Ok(output));
            }
            Ok(Poll::Pending) => {}
            Err(_) => {
                let _ = drop_in_handler_scope(future.as_mut());
                runtime.handler_panicked("dispatch", identity);
                return Poll::Ready(Err(DispatchRemoteError::HandlerPanic));
            }
        }
        // 首次挂起才登记计时器，首个 poll 就完成的调用不触碰 timer driver。
        let expiry = expiry.get_or_insert_with(|| Box::pin(tokio::time::sleep_until(deadline)));
        if expiry.as_mut().poll(context).is_pending() {
            return Poll::Pending;
        }
        discard_local(runtime, identity, future.as_mut());
        Poll::Ready(Err(DispatchRemoteError::Timeout))
    })
}

fn discard_local<F>(runtime: &Runtime, identity: &'static str, future: Pin<&mut Option<F>>) {
    if drop_in_handler_scope(future).is_err() {
        runtime.handler_panicked("dispatch", identity);
    }
}

fn drop_in_handler_scope<F>(mut future: Pin<&mut Option<F>>) -> std::thread::Result<()> {
    std::panic::catch_unwind(AssertUnwindSafe(|| {
        kxed_core::within_handler(|| future.set(None))
    }))
}
