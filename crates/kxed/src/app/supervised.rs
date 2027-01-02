use super::sd_notify::SdNotifier;
use super::start::{Startup, aborted_startup, spawn_startup};
use super::{App, Running};
use crate::Result;
use crate::logging::LogGuard;
use crate::server::{ShutdownSignal, ShutdownSignals};
use std::future::Future;
use std::ops::Deref;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use tokio_util::task::AbortOnDropHandle;

/// 第二个停机信号强制结束进程时的退出码。
const FORCED_EXIT_CODE: i32 = 1;

/// 停机完成后关闭 runtime 的上限。tokio runtime 析构会一直等卡住的 `spawn_blocking`（含 `tokio::fs`），`#[tokio::main]` 的进程因此可能在停机完成后永不退出。
/// 5s 摘流、12s 生命周期、3s Fabric 再加它，仍在 30s 部署窗口内。
const RUNTIME_SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

/// `#[kxed::main]` 的展开入口：在自建的多线程 runtime 上运行 `main`，返回后 runtime 至多再等 2s，卡住的阻塞任务不会让进程挂住。
#[doc(hidden)]
pub fn run_main<T>(main: impl Future<Output = T>) -> T {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("kxed::main could not build the Tokio runtime");
    let output = runtime.block_on(main);
    runtime.shutdown_timeout(RUNTIME_SHUTDOWN_GRACE);
    output
}

/// 由 `App::supervise` 返回的进程入口：持有启动前注册的 SIGINT/SIGTERM，启动后的业务步骤完成后用 `wait` 交还给与 `App::run` 相同的退出路径。
pub struct Supervised {
    running: Running,
    signals: ShutdownSignals,
    sd_notify: Option<SdNotifier>,
    watchdog: Option<AbortOnDropHandle<()>>,
    _logs: Option<LogGuard>,
}

impl Deref for Supervised {
    type Target = Running;

    fn deref(&self) -> &Running {
        &self.running
    }
}

impl App {
    /// 按 `#[kxed::main]` 记下的命令行分发：没有参数或第一个参数是 `serve` 时启动服务，等待 SIGINT 或 SIGTERM 后走逆序退出路径（启动期收到信号时回滚后成功返回）；带子命令时执行这条命令后返回；没经过 `#[kxed::main]` 的进程带着本 App 的命令运行时不启动服务，以 64 结束。
    /// 停机信号注册失败、[`Self::start`] 的任一启动失败或停机收尾失败时返回错误；命令失败与未经 `#[kxed::main]` 的命令返回 [`Exit`](crate::app::Exit)。
    pub async fn run(self) -> Result<()> {
        match Box::pin(self.supervise()).await? {
            Some(supervised) => supervised.wait().await,
            None => Ok(()),
        }
    }

    /// 与 [`Self::run`] 同一分发。`None` 表示无需再等待：启动期收到停机信号且已回滚，或这次进程执行的是命令。
    /// 停机信号注册失败或 [`Self::start`] 的任一启动失败时返回错误；命令失败返回 [`Exit`](crate::app::Exit)。
    pub async fn supervise(self) -> Result<Option<Supervised>> {
        let Some(argv) = super::cli::recorded_argv() else {
            if let Some(code) = super::cli::refuse_undispatched(&self) {
                return Err(super::cli::Exit { code }.into());
            }
            return Box::pin(self.serve()).await;
        };
        let mut console = super::cli::Console::stdio();
        match super::cli::dispatch(self, argv.to_vec(), &mut console).await {
            super::cli::Dispatched::Serve(app) => Box::pin((*app).serve()).await,
            super::cli::Dispatched::Exit(0) => Ok(None),
            super::cli::Dispatched::Exit(code) => Err(super::cli::Exit { code }.into()),
        }
    }

    async fn serve(mut self) -> Result<Option<Supervised>> {
        let logs = self.install_logging()?;
        // 必须早于启动注册：否则启动期的 SIGTERM 要么直接杀掉进程跳过回滚，要么被吞掉。
        let mut signals = ShutdownSignals::register()?;
        let (abort, aborted) = oneshot::channel();
        let startup = spawn_startup(self, aborted);
        tokio::pin!(startup);
        tokio::select! {
            started = &mut startup => match started.and_then(|started| match started {
                Startup::Ready(running) => Ok(running),
                Startup::Aborted(result) => result.and_then(|()| Err(aborted_startup())),
            }) {
                Ok(running) => {
                    let sd_notify = SdNotifier::from_process_env();
                    let watchdog = sd_notify.as_ref().and_then(|notifier| {
                        notifier.notify_ready();
                        notifier.spawn_watchdog(running.runtime.clone())
                    });
                    Ok(Some(Supervised {
                        running: *running,
                        signals,
                        sd_notify,
                        watchdog,
                        _logs: logs,
                    }))
                }
                // main 返回的 Err 只在 stderr 写一行文本；JSON 日志的采集方要在这里看到启动失败。
                Err(error) => {
                    tracing::error!(target: "kxed::plugin", error = %error, "startup failed");
                    Err(error)
                }
            },
            signal = signals.recv() => {
                signal?;
                tracing::info!(target: "kxed::plugin", "shutdown signal received during startup, rolling back");
                let started = Instant::now();
                drop(abort);
                match or_force_exit(&mut signals, true, startup).await? {
                    Startup::Ready(running) => {
                        or_force_exit(&mut signals, true, running.shutdown()).await?;
                        Ok(None)
                    }
                    Startup::Aborted(result) => {
                        tracing::info!(
                            target: "kxed::plugin",
                            elapsed_ms = started.elapsed().as_millis() as u64,
                            outcome = if result.is_ok() { "ok" } else { "error" },
                            "startup rollback finished"
                        );
                        result.map(|()| None)
                    }
                }
            }
        }
    }
}

impl Supervised {
    /// 等到停机信号或 `Running::terminal_failure`（plugin 或 Fabric task）再停机。
    /// 终局失败返回错误，进程非零退出后由进程管理器重启，否则 `/healthz` 仍为 ok 而 `/readyz` 永久 503。
    pub async fn wait(self) -> Result<()> {
        let Self {
            mut running,
            mut signals,
            sd_notify,
            mut watchdog,
            _logs,
        } = self;
        let failed = tokio::select! {
            signal = signals.recv() => {
                drop(watchdog.take());
                if matches!(signal, Ok(ShutdownSignal::Terminate)) {
                    retire(&mut running, &mut signals, sd_notify.as_ref()).await;
                }
                if let Some(notifier) = &sd_notify {
                    notifier.notify_stopping();
                }
                tracing::info!(target: "kxed::plugin", "shutdown signal received, shutting down");
                let shutdown = or_force_exit(&mut signals, true, running.shutdown()).await;
                signal?;
                return shutdown;
            }
            failures = running.terminal_failure() => failures,
        };
        drop(watchdog.take());
        if let Some(notifier) = &sd_notify {
            notifier.notify_stopping();
        }
        let summary = failed
            .iter()
            .map(|(plugin, reasons)| format!("{plugin}: {}", reasons.join("; ")))
            .collect::<Vec<_>>()
            .join(", ");
        tracing::error!(target: "kxed::plugin", failures = %summary, "plugin failed terminally, shutting down");
        if let Err(error) = or_force_exit(&mut signals, false, running.shutdown()).await {
            tracing::error!(error = %error, "runtime shutdown failed");
        }
        Err(format!("plugin failed terminally: {summary}").into())
    }

    /// 启动后的业务步骤失败时显式停机，不能靠 Drop；停机期间要收到两个信号才强制退出。
    pub async fn shutdown(self) -> Result<()> {
        let Self {
            running,
            mut signals,
            sd_notify,
            watchdog,
            _logs,
        } = self;
        drop(watchdog);
        if let Some(notifier) = &sd_notify {
            notifier.notify_stopping();
        }
        or_force_exit(&mut signals, false, running.shutdown()).await
    }
}

/// Kubernetes 的 endpoint 摘除与 SIGTERM 并行发生，摘流段里 readyz 已是 503 但业务照常接纳，等 `server.shutdown.drain_delay` 让负载均衡停止转发；
/// 期间收到第二个停机信号按 SPEC 合同立刻中止等待并以非零退出码终止进程。
async fn retire(
    running: &mut Running,
    signals: &mut ShutdownSignals,
    sd_notify: Option<&SdNotifier>,
) {
    // 即使 drain_delay=0 也经同一入口进入不可逆退出中状态，关闭新后台领取并锁定管理端恢复。
    running.begin_retiring();
    let delay = running.runtime.limits.shutdown.drain_delay;
    if delay.is_zero() {
        return;
    }
    if let Some(notifier) = sd_notify {
        notifier.notify_status("Draining");
    }
    tracing::info!(target: "kxed::plugin", drain_delay_ms = delay.as_millis() as u64, "SIGTERM received, readiness withdrawn before shutdown");
    if wait_drain_delay(delay, async {
        let _ = signals.recv().await;
    })
    .await
    {
        running.cleanup_addr_file();
        tracing::error!(target: "kxed::plugin", "second shutdown signal received during drain delay, forcing exit");
        std::process::exit(FORCED_EXIT_CODE);
    }
}

/// 返回 `true` 表示在摘流等待期间收到了第二个停机信号，调用方应立刻强制非零退出。
async fn wait_drain_delay(delay: Duration, second_signal: impl Future<Output = ()>) -> bool {
    tokio::select! {
        biased;
        () = second_signal => true,
        () = tokio::time::sleep(delay) => false,
    }
}

/// 停机卡住时信号是唯一的出口，不能再等 lifecycle 的 deadline。
/// `signalled` 表示这次停机本身由信号触发，此时下一个信号即为第二个；否则第一个信号只记录，第二个才强制退出。
pub(super) async fn or_force_exit<T>(
    signals: &mut ShutdownSignals,
    mut signalled: bool,
    stopping: impl Future<Output = T>,
) -> T {
    tokio::pin!(stopping);
    loop {
        tokio::select! {
            biased;
            output = &mut stopping => return output,
            _ = signals.recv() => {
                if signalled {
                    tracing::error!(target: "kxed::plugin", "second shutdown signal received, forcing exit");
                    std::process::exit(FORCED_EXIT_CODE);
                }
                signalled = true;
                tracing::info!(target: "kxed::plugin", "shutdown signal received while shutting down, a second signal forces exit");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    /// 卡住的 `spawn_blocking` 不让 `#[kxed::main]` 挂住：上界取 2s 收尾与 20s 部署窗口的几何中点。
    #[test]
    fn a_stuck_blocking_task_does_not_hold_the_process_after_main_returns() {
        let started = std::time::Instant::now();
        let output = super::run_main(async {
            let (sender, stuck) = std::sync::mpsc::channel::<()>();
            let (entered, running) = std::sync::mpsc::channel::<()>();
            std::mem::forget(sender);
            drop(tokio::task::spawn_blocking(move || {
                let _ = entered.send(());
                stuck.recv()
            }));
            running.recv().unwrap();
            7
        });
        assert_eq!(output, 7);
        let elapsed = started.elapsed();
        assert!(
            elapsed < std::time::Duration::from_millis(6_325),
            "{elapsed:?}"
        );
    }

    #[tokio::test]
    async fn second_signal_during_drain_delay_requests_forced_exit() {
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        tx.send(()).unwrap();
        let forced = super::wait_drain_delay(std::time::Duration::from_secs(60), async {
            let _ = rx.await;
        })
        .await;
        assert!(forced);

        let forced =
            super::wait_drain_delay(std::time::Duration::from_millis(10), std::future::pending())
                .await;
        assert!(!forced);
    }
}
