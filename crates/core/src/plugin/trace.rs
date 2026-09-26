use super::{PluginError, PluginFuture, PluginPhase, PluginResult};
use futures_util::FutureExt;
use std::any::Any;
use std::panic::{catch_unwind, AssertUnwindSafe};

pub(super) fn catch_sync(f: impl FnOnce() -> PluginResult) -> PluginResult {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|payload| Err(hook_panicked(payload)))
}

pub(super) async fn run_hook<'a>(factory: impl FnOnce() -> PluginFuture<'a>) -> PluginResult {
    let future = catch_unwind(AssertUnwindSafe(factory)).map_err(hook_panicked)?;
    AssertUnwindSafe(future)
        .catch_unwind()
        .await
        .unwrap_or_else(|payload| Err(hook_panicked(payload)))
}

fn hook_panicked(payload: Box<dyn Any + Send>) -> PluginError {
    PluginError::message(format!(
        "plugin lifecycle hook panicked: {}",
        crate::transport::panic_message(payload.as_ref())
    ))
}

pub(super) fn hook_started(plugin: &'static str, phase: PluginPhase) {
    tracing::info!(
        target: "kxed::plugin",
        plugin,
        phase = %phase,
        status = "started",
        "plugin lifecycle hook"
    );
}

pub(super) fn hook_finished(plugin: &'static str, phase: PluginPhase, result: &PluginResult) {
    match result {
        Ok(()) => tracing::info!(
            target: "kxed::plugin",
            plugin,
            phase = %phase,
            status = "completed",
            "plugin lifecycle hook"
        ),
        Err(error) => hook_failed(plugin, phase, error),
    }
}

pub(super) fn hook_failed(plugin: &'static str, phase: PluginPhase, error: &PluginError) {
    tracing::error!(
        target: "kxed::plugin",
        plugin,
        phase = %phase,
        status = "failed",
        error = %error,
        "plugin lifecycle hook"
    );
}
