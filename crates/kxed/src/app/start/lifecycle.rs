use super::super::builder::CronRegistration;
use super::super::App;
use super::{BoxError, Startup};
use crate::assembly::TransportState;
use crate::runtime::{Runtime, RuntimeOwner};
use crate::Result;
use kxed_runtime::task::TaskService;
use std::future::Future;
use std::sync::Arc;
use tokio::sync::oneshot;
use tracing::Instrument;

pub(in crate::app) fn aborted_startup() -> BoxError {
    "application startup was aborted".into()
}

/// 启动运行在独立 task 中：调用方取消时仍能完成已启动 plugin 的 drain/shutdown 与 kernel 停机。
pub(in crate::app) fn spawn_startup(
    app: App,
    aborted: oneshot::Receiver<()>,
) -> impl Future<Output = Result<Startup>> {
    kxed_core::install_handler_panic_hook();
    let task = tokio::spawn(
        async move {
            let startup = app.boot(aborted).await;
            if let Ok(Startup::Aborted(Err(error))) = &startup {
                tracing::error!(error = %error, "aborted startup cleanup failed");
            }
            startup
        }
        .in_current_span(),
    );
    async move {
        match task.await {
            Ok(result) => result,
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            Err(error) => Err(format!("startup task failed: {error}").into()),
        }
    }
}

/// RuntimeOwner 的 Drop 只执行紧急停机而不发 Departing；owner 建立后的启动错误统一经 abandon 收尾。
pub(super) async fn abandon_with(owner: RuntimeOwner, error: BoxError) -> BoxError {
    if let Err(cleanup) = owner.abandon().await {
        tracing::error!(error = %cleanup, "startup rollback cleanup failed");
    }
    error
}

/// 排程依赖已激活的 TaskService，在全部 plugin ready 后执行；未声明 `App::cron` 时同样执行对账以收敛本代次的计划集合。
pub(super) async fn schedule_crons(
    service: Option<Arc<TaskService>>,
    crons: Vec<CronRegistration>,
    declared: &[(&'static str, &'static str)],
    generation: u64,
) -> Result<()> {
    let Some(service) = service else {
        if crons.is_empty() {
            return Ok(());
        }
        return Err("App::cron requires the TaskService".into());
    };
    if !crons.is_empty() {
        tracing::info!(
            generation,
            "declaring App::cron schedules; a process of a lower generation neither rewrites nor cancels them"
        );
    }
    for schedule in crons {
        schedule(service.clone(), generation).await?;
    }
    // 对账仅清理未再声明的计划，存储暂不可用时转入后台重试而不阻塞启动。
    service
        .reconcile_app_crons(declared.to_vec(), generation)
        .await;
    Ok(())
}

pub(super) fn running_parts(owner: &RuntimeOwner) -> Result<(Arc<Runtime>, Arc<TransportState>)> {
    let state = owner.plugins().app_state();
    let runtime = state
        .require::<crate::assembly::RuntimeViewState>()?
        .runtime
        .clone();
    let transport = state.require::<TransportState>()?;
    Ok((runtime, transport))
}
