mod render;
mod storage;
mod summary;
#[cfg(test)]
mod tests;

use std::sync::{Arc, OnceLock};
use std::time::Duration;
use storage::{LocalPrometheusRecorder, RecorderState};
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// 与原 exporter 自带 upkeep 相同周期；histogram 样本在 upkeep 前只追加不汇总，无人抓取 /metrics 时会无界增长。
const UPKEEP_INTERVAL: Duration = Duration::from_secs(5);

/// 进程内全局应用指标句柄，使用 `std::time::Instant` 单调时钟，避免 `quanta` 启动期 200ms 时钟校准自旋。
#[derive(Clone)]
pub(crate) struct RecorderHandle {
    state: Arc<RecorderState>,
}

impl RecorderHandle {
    pub(crate) fn run_upkeep(&self) {
        self.state.drain_histograms();
    }

    pub(crate) fn render(&self) -> String {
        self.state.drain_histograms();
        render::render_state(&self.state)
    }
}

/// `metrics::set_global_recorder` 进程内只能成功一次，而 `APP_SLOT` 允许顺序运行多个 App。
/// handle 在第一次 runtime 组装时落进 OnceLock，之后的 App 复用同一个 recorder，应用计数跨 App 连续累积，第二次组装既不重装也不 panic。
static HANDLE: OnceLock<Option<RecorderHandle>> = OnceLock::new();

/// runtime 组装期调用，保证应用在 handler 里的埋点从进程启动起就有 recorder 接收。
pub(crate) fn install() -> Option<&'static RecorderHandle> {
    HANDLE
        .get_or_init(|| {
            let state = Arc::new(RecorderState::default());
            let recorder = LocalPrometheusRecorder::new(Arc::clone(&state));
            match metrics::set_global_recorder(recorder) {
                Ok(()) => Some(RecorderHandle { state }),
                Err(error) => {
                    // 应用自己先装了 recorder 时埋点归它渲染，facade 不抢占也不假装安装成功。
                    tracing::warn!(%error, "global metrics recorder already installed; application metrics stay out of the kxed /metrics output");
                    None
                }
            }
        })
        .as_ref()
}

/// recorder 由 kxed 安装时，每个 App 的 runtime 在停机前负责 upkeep。
pub(crate) fn spawn_upkeep(mut shutdown: watch::Receiver<bool>) -> Option<JoinHandle<()>> {
    let handle = install()?;
    Some(tokio::spawn(async move {
        loop {
            tokio::select! {
                () = crate::server::wait_for_watch(&mut shutdown) => break,
                () = tokio::time::sleep(UPKEEP_INTERVAL) => handle.run_upkeep(),
            }
        }
    }))
}

/// 把应用埋点接在框架手写的 kxed_* 文本之后、custom renderer 之前。
/// 没有任何应用埋点时 `render()` 返回空串，此处不写入，避免多出空行。
pub(crate) fn render_into(output: &mut String) {
    let Some(handle) = install() else {
        return;
    };
    let rendered = handle.render();
    if rendered.is_empty() {
        return;
    }
    if !output.ends_with('\n') {
        output.push('\n');
    }
    output.push_str(&rendered);
    if !output.ends_with('\n') {
        output.push('\n');
    }
}
