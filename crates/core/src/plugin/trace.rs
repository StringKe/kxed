use super::api::HookFuture;
use super::tasks::{panicked, task_site};
use super::{PluginError, PluginPhase, PluginResult};
use crate::transport::{CaughtPanic, catch_handler_panic, catch_handler_panic_sync};

pub(super) fn catch_sync(f: impl FnOnce() -> PluginResult) -> PluginResult {
    catch_handler_panic_sync(f).unwrap_or_else(|caught| Err(hook_panicked(caught)))
}

pub(super) async fn run_hook<'a>(
    plugin: &'static str,
    phase: PluginPhase,
    factory: impl FnOnce() -> HookFuture<'a>,
) -> PluginResult {
    let future = catch_handler_panic_sync(factory).map_err(hook_panicked)?;
    catch_handler_panic(task_site(plugin, &phase.to_string()), future)
        .await
        .unwrap_or_else(|caught| Err(hook_panicked(caught)))
}

fn hook_panicked(caught: CaughtPanic) -> PluginError {
    PluginError::message(format!("plugin lifecycle hook {}", panicked(&caught)))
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
