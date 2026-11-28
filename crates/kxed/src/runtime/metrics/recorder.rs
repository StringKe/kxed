use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// 与 exporter 自带 upkeep 相同周期；histogram 样本在 upkeep 前只追加不汇总，无人抓取 /metrics 时会无界增长。
const UPKEEP_INTERVAL: Duration = Duration::from_secs(5);

/// `metrics::set_global_recorder` 进程内只能成功一次，而 `APP_SLOT` 允许顺序运行多个 App。
/// handle 在第一次 runtime 组装时落进 OnceLock，之后的 App 复用同一个 recorder，应用计数跨 App 连续累积，第二次组装既不重装也不 panic。
static HANDLE: OnceLock<Option<PrometheusHandle>> = OnceLock::new();

/// runtime 组装期调用，保证应用在 handler 里的埋点从进程启动起就有 recorder 接收。
pub(crate) fn install() -> Option<&'static PrometheusHandle> {
    HANDLE
        .get_or_init(|| match PrometheusBuilder::new().install_recorder() {
            Ok(handle) => Some(handle),
            Err(error) => {
                // 应用自己先装了 recorder 时埋点归它渲染，facade 不抢占也不假装安装成功。
                tracing::warn!(%error, "global metrics recorder already installed; application metrics stay out of the kxed /metrics output");
                None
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
                () = crate::runtime::wait_for_watch(&mut shutdown) => break,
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

#[cfg(test)]
mod tests {
    use crate::runtime::boot_runtime;
    use kxed_runtime::fabric::FabricSettings as InternalFabricConfig;
    use std::sync::Arc;
    use std::time::Duration;

    async fn runtime() -> Arc<crate::runtime::Runtime> {
        let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
        boot_runtime(config, 1, Duration::from_secs(30), None)
            .await
            .expect("runtime")
    }

    /// 应用只用 `metrics::counter!` 埋点，不做任何 exporter 配置，数据就必须出现在 /metrics。
    #[tokio::test]
    async fn application_counters_reach_the_metrics_text() {
        let runtime = runtime().await;
        metrics::counter!("recorder_probe_total").increment(3);

        let output = runtime.render_metrics();
        assert!(
            output.contains("recorder_probe_total 3"),
            "application counter missing from /metrics: {output}"
        );
        assert!(output.contains("kxed_ready 0"));
        assert!(output.contains("kxed_handler_panic_total 0"));
        assert!(output.ends_with('\n'));

        runtime.shutdown().await.expect("shutdown");
    }

    /// 应用埋点插在框架文本和 custom renderer 之间，拼接不能粘行，custom renderer 仍是最后一段。
    #[tokio::test]
    async fn appended_sections_keep_valid_exposition_format() {
        let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
        let renderer: crate::protocol::http::MetricsRenderer =
            Arc::new(|| "kxed_custom_probe 7\n".to_string());
        let runtime = boot_runtime(config, 1, Duration::from_secs(30), Some(renderer))
            .await
            .expect("runtime");
        metrics::counter!("recorder_format_probe_total").increment(1);

        let output = runtime.render_metrics();
        assert!(output.contains("recorder_format_probe_total 1"));
        assert!(output.ends_with("kxed_custom_probe 7\n"));
        for line in output.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let value = line
                .rsplit(' ')
                .next()
                .expect("sample line carries a value");
            assert!(
                value.parse::<f64>().is_ok(),
                "malformed exposition line: {line}"
            );
        }

        runtime.shutdown().await.expect("shutdown");
    }

    /// `APP_SLOT` 允许同一进程顺序运行多个 App，第二次组装不能因为 recorder 已安装而失败。
    #[tokio::test]
    async fn sequential_runtimes_reuse_the_installed_recorder() {
        let first = runtime().await;
        first.shutdown().await.expect("first shutdown");

        let second = runtime().await;
        metrics::counter!("recorder_second_runtime_total").increment(1);
        assert!(second
            .render_metrics()
            .contains("recorder_second_runtime_total 1"));

        second.shutdown().await.expect("second shutdown");
    }
}
