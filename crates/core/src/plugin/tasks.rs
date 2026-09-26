use super::health::PluginActivation;
use super::PluginResult;
use futures_util::future::poll_fn;
use futures_util::FutureExt;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::task::Poll;
use tokio::sync::{oneshot, watch};

pub(super) const PLUGIN_FAILURE_CAPACITY: usize = 64;
const PLUGIN_FAILURE_MESSAGE_BYTES: usize = 1024;

#[derive(Clone)]
pub struct PluginStopToken {
    pub(crate) receiver: watch::Receiver<bool>,
}

impl PluginStopToken {
    pub fn is_cancelled(&self) -> bool {
        *self.receiver.borrow()
    }

    pub async fn cancelled(&self) {
        let mut receiver = self.receiver.clone();
        if *receiver.borrow() {
            return;
        }
        while receiver.changed().await.is_ok() {
            if *receiver.borrow() {
                return;
            }
        }
    }
}

/// 让没有 PluginManager 的单测能驱动 service future 的取消路径。
/// 生产路径的 token 一律由 TaskGroup 发放，这个句柄不参与 lifecycle。
#[doc(hidden)]
pub struct PluginStopSignal(watch::Sender<bool>);

impl PluginStopSignal {
    pub fn new() -> (Self, PluginStopToken) {
        let (sender, receiver) = watch::channel(false);
        (Self(sender), PluginStopToken { receiver })
    }

    pub fn cancel(&self) {
        let _ = self.0.send(true);
    }
}

pub(crate) async fn run_service<F>(
    activation: PluginActivation,
    stop: PluginStopToken,
    startup: oneshot::Sender<Result<(), String>>,
    future: F,
) -> Option<String>
where
    F: Future<Output = PluginResult> + Send + 'static,
{
    let activated = tokio::select! {
        activated = activation.services_activated() => activated,
        _ = stop.cancelled() => false,
    };
    if !activated {
        return None;
    }
    let mut future = Box::pin(AssertUnwindSafe(future).catch_unwind());
    let first = poll_fn(|context| {
        Poll::Ready(match future.as_mut().poll(context) {
            Poll::Pending => None,
            Poll::Ready(result) => Some(result),
        })
    })
    .await;
    if let Some(result) = first {
        let failure = task_failure(&result, false, stop.is_cancelled());
        let _ = startup.send(failure.clone().map_or(Ok(()), Err));
        return failure;
    }
    let _ = startup.send(Ok(()));
    // Active 已提交时，consumer 必须走自己的 drain，不能因同时收到 stop 丢掉已接纳工作。
    let activated = tokio::select! {
        biased;
        activated = activation.activated() => activated,
        _ = stop.cancelled() => false,
    };
    if !activated {
        return None;
    }
    let result = future.await;
    task_failure(&result, false, stop.is_cancelled())
}

pub(crate) async fn run_work<F>(future: F) -> Option<String>
where
    F: Future<Output = PluginResult> + Send + 'static,
{
    let result = AssertUnwindSafe(future).catch_unwind().await;
    task_failure(&result, true, false)
}

fn task_failure(
    result: &Result<PluginResult, Box<dyn std::any::Any + Send>>,
    completion_allowed: bool,
    stopped: bool,
) -> Option<String> {
    let failure = match result {
        Ok(Ok(())) if completion_allowed || stopped => None,
        Ok(Ok(())) => Some("exited before plugin drain".to_string()),
        Ok(Err(error)) => Some(error.to_string()),
        Err(payload) => Some(format!(
            "panicked: {}",
            crate::transport::panic_message(payload.as_ref())
        )),
    };
    failure.map(bounded_failure)
}

pub(super) fn bounded_failure(mut message: String) -> String {
    if message.len() <= PLUGIN_FAILURE_MESSAGE_BYTES {
        return message;
    }
    message.truncate(message.floor_char_boundary(PLUGIN_FAILURE_MESSAGE_BYTES));
    message
}
