use super::PluginResult;
use super::health::PluginActivation;
use crate::transport::slow_poll::HandlerSite;
use crate::transport::{CaughtPanic, catch_handler_panic};
use futures_util::future::poll_fn;
use std::future::Future;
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
        let _ = self.receiver.clone().wait_for(|stopped| *stopped).await;
    }
}

/// 让没有 PluginManager 的单测能驱动 service future 的取消路径。
/// 生产路径的 token 一律由 TaskGroup 发放，这个句柄不参与 lifecycle。
#[cfg(any(test, feature = "testing"))]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub struct PluginStopSignal(watch::Sender<bool>);

#[cfg(any(test, feature = "testing"))]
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
    site: HandlerSite,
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
    let mut future = Box::pin(catch_handler_panic(site, future));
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
        activated = activation.is_activated() => activated,
        _ = stop.cancelled() => false,
    };
    if !activated {
        return None;
    }
    let result = future.await;
    task_failure(&result, false, stop.is_cancelled())
}

pub(crate) async fn run_work<F>(site: HandlerSite, future: F) -> Option<String>
where
    F: Future<Output = PluginResult> + Send + 'static,
{
    let result = catch_handler_panic(site, future).await;
    task_failure(&result, true, false)
}

fn task_failure(
    result: &Result<PluginResult, CaughtPanic>,
    completion_allowed: bool,
    stopped: bool,
) -> Option<String> {
    let failure = match result {
        Ok(Ok(())) if completion_allowed || stopped => None,
        Ok(Ok(())) => Some("exited before plugin drain".to_string()),
        Ok(Err(error)) => Some(error.to_string()),
        Err(caught) => Some(panicked(caught)),
    };
    failure.map(bounded_failure)
}

/// 受管任务在慢 poll 日志里的归属：任务名只在 plugin 内唯一，前面加上 plugin 才能定位。
pub(super) fn task_site(plugin: &'static str, task: &str) -> HandlerSite {
    ("plugin", format!("{plugin}/{task}")).into()
}

/// panic payload 可能含业务数据，与 handler panic 同一口径只留源码位置。
pub(super) fn panicked(caught: &CaughtPanic) -> String {
    match &caught.location {
        Some(location) => format!("panicked at {location}"),
        None => "panicked".to_string(),
    }
}

pub(super) fn bounded_failure(mut message: String) -> String {
    if message.len() <= PLUGIN_FAILURE_MESSAGE_BYTES {
        return message;
    }
    message.truncate(message.floor_char_boundary(PLUGIN_FAILURE_MESSAGE_BYTES));
    message
}
