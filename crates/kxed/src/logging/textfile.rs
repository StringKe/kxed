//! Prometheus textfile collector 原子导出：经同目录唯一临时文件写入、`sync_all`、设权限再原子 `rename`。

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const DEFAULT_UNIX_MODE: u32 = 0o644;

/// Prometheus 文本格式支持的指标类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrometheusMetricKind {
    Gauge,
    Counter,
    Histogram,
}

impl PrometheusMetricKind {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Gauge => "gauge",
            Self::Counter => "counter",
            Self::Histogram => "histogram",
        }
    }
}

/// 指标元信息声明：名称、说明与类型集中声明，样本按引用绑定。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrometheusMetric {
    pub name: &'static str,
    pub help: &'static str,
    pub kind: PrometheusMetricKind,
}

/// 单条 Prometheus 指标样本。
#[derive(Clone, Debug, PartialEq)]
pub struct PrometheusSample {
    metric: &'static PrometheusMetric,
    suffix: &'static str,
    labels: Vec<(&'static str, String)>,
    value: f64,
}

impl PrometheusSample {
    pub fn new(metric: &'static PrometheusMetric, value: f64) -> Self {
        Self {
            metric,
            suffix: "",
            labels: Vec::new(),
            value,
        }
    }

    /// 构造带序列后缀的样本（如直方图的 `_bucket`、`_sum`、`_count`）。
    pub fn with_suffix(
        metric: &'static PrometheusMetric,
        suffix: &'static str,
        value: f64,
    ) -> Self {
        Self {
            metric,
            suffix,
            labels: Vec::new(),
            value,
        }
    }

    #[must_use]
    pub fn label(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.labels.push((name, value.into()));
        self
    }
}

/// 面向 `node_exporter` textfile collector 的原子写入目标。
#[derive(Clone, Debug)]
pub struct PrometheusTextfile {
    path: PathBuf,
    unix_mode: u32,
}

impl PrometheusTextfile {
    /// `file_name` 形如 `service_metrics.prom`，写入时经同目录唯一临时文件原子替换。
    pub fn new(dir: impl AsRef<Path>, file_name: &str) -> Self {
        Self {
            path: dir.as_ref().join(file_name),
            unix_mode: DEFAULT_UNIX_MODE,
        }
    }

    /// 覆盖写入后在 Unix 平台上设置的权限位（默认 `0o644`，兼容受限服务 UMask）。
    #[must_use]
    pub fn with_unix_mode(mut self, mode: u32) -> Self {
        self.unix_mode = mode;
        self
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub async fn write(&self, samples: &[PrometheusSample]) -> std::io::Result<()> {
        self.write_raw(render_prometheus_text(samples)).await
    }

    pub async fn write_raw(&self, body: impl AsRef<[u8]>) -> std::io::Result<()> {
        let this = self.clone();
        let body = body.as_ref().to_vec();
        tokio::task::spawn_blocking(move || this.write_raw_sync(body))
            .await
            .map_err(std::io::Error::other)?
    }

    pub fn write_sync(&self, samples: &[PrometheusSample]) -> std::io::Result<()> {
        self.write_raw_sync(render_prometheus_text(samples))
    }

    pub fn write_raw_sync(&self, body: impl AsRef<[u8]>) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        kxed_utils::fs::atomic_write(&self.path, body.as_ref(), Some(self.unix_mode))
    }
}

/// 按 Prometheus 文本格式渲染样本：同名指标连续聚合输出，`# HELP` 与 `# TYPE` 各输出一次。
pub fn render_prometheus_text(samples: &[PrometheusSample]) -> String {
    let mut order: Vec<&'static PrometheusMetric> = Vec::new();
    for sample in samples {
        if !order.iter().any(|metric| metric.name == sample.metric.name) {
            order.push(sample.metric);
        }
    }

    let mut out = String::new();
    for metric in order {
        let _ = writeln!(out, "# HELP {} {}", metric.name, escape_help(metric.help));
        let _ = writeln!(out, "# TYPE {} {}", metric.name, metric.kind.as_str());

        for sample in samples
            .iter()
            .filter(|sample| sample.metric.name == metric.name)
        {
            out.push_str(metric.name);
            out.push_str(sample.suffix);
            if !sample.labels.is_empty() {
                out.push('{');
                for (index, (name, value)) in sample.labels.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    out.push_str(name);
                    out.push_str("=\"");
                    out.push_str(&escape_label(value));
                    out.push('"');
                }
                out.push('}');
            }
            let _ = writeln!(out, " {}", sample.value);
        }
    }
    out
}

fn escape_help(help: &str) -> String {
    help.replace('\\', "\\\\").replace('\n', "\\n")
}

fn escape_label(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

#[cfg(test)]
mod tests {
    use super::{
        PrometheusMetric, PrometheusMetricKind, PrometheusSample, PrometheusTextfile,
        render_prometheus_text,
    };

    static PENDING: PrometheusMetric = PrometheusMetric {
        name: "demo_spool_pending_items",
        help: "pending items\nin spool",
        kind: PrometheusMetricKind::Gauge,
    };
    static LATENCY: PrometheusMetric = PrometheusMetric {
        name: "demo_req_duration_seconds",
        help: "request latency",
        kind: PrometheusMetricKind::Histogram,
    };

    #[test]
    fn groups_metrics_and_escapes_help_and_labels() {
        let text = render_prometheus_text(&[
            PrometheusSample::new(&PENDING, 3.0).label("cell", "edge-01"),
            PrometheusSample::with_suffix(&LATENCY, "_bucket", 2.0).label("le", "0.5"),
            PrometheusSample::new(&PENDING, 0.0).label("cell", "a\"b\\c\nd"),
            PrometheusSample::with_suffix(&LATENCY, "_count", 2.0),
        ]);

        assert_eq!(
            text,
            concat!(
                "# HELP demo_spool_pending_items pending items\\nin spool\n",
                "# TYPE demo_spool_pending_items gauge\n",
                "demo_spool_pending_items{cell=\"edge-01\"} 3\n",
                "demo_spool_pending_items{cell=\"a\\\"b\\\\c\\nd\"} 0\n",
                "# HELP demo_req_duration_seconds request latency\n",
                "# TYPE demo_req_duration_seconds histogram\n",
                "demo_req_duration_seconds_bucket{le=\"0.5\"} 2\n",
                "demo_req_duration_seconds_count 2\n",
            )
        );
    }

    fn unique_dir(label: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "kxed-prom-textfile-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn dir_entries(dir: &std::path::Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[tokio::test]
    async fn atomic_write_sets_mode_and_cleans_staging() {
        let dir = unique_dir("basic");
        let file = PrometheusTextfile::new(&dir, "service.prom");

        file.write(&[PrometheusSample::new(&PENDING, 5.0)])
            .await
            .unwrap();
        assert_eq!(dir_entries(&dir), vec!["service.prom".to_owned()]);
        let content = std::fs::read_to_string(file.path()).unwrap();
        assert!(content.contains("demo_spool_pending_items 5"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(file.path()).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o644);
        }

        file.write_sync(&[PrometheusSample::new(&PENDING, 9.0)])
            .unwrap();
        let replaced = std::fs::read_to_string(file.path()).unwrap();
        assert!(replaced.contains("demo_spool_pending_items 9"));
        assert_eq!(dir_entries(&dir), vec!["service.prom".to_owned()]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn concurrent_writes_succeed_without_leaving_temp_files() {
        let dir = unique_dir("concurrent");
        let file = PrometheusTextfile::new(&dir, "service.prom");

        let mut tasks = Vec::new();
        for worker in 0..16usize {
            let file = file.clone();
            tasks.push(tokio::spawn(async move {
                for step in 0..4usize {
                    let value = (worker * 10 + step) as f64;
                    file.write(&[PrometheusSample::new(&PENDING, value)])
                        .await
                        .unwrap();
                }
            }));
        }
        for task in tasks {
            task.await.unwrap();
        }

        assert_eq!(dir_entries(&dir), vec!["service.prom".to_owned()]);
        let content = std::fs::read_to_string(file.path()).unwrap();
        assert!(content.starts_with("# HELP demo_spool_pending_items "));
        assert!(content.contains("\n# TYPE demo_spool_pending_items gauge\n"));
        assert!(content.contains("demo_spool_pending_items "));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_rename_leaves_no_temp_files() {
        let dir = unique_dir("rename-fail");
        let target_dir = dir.join("service.prom");
        std::fs::create_dir_all(&target_dir).unwrap();

        let file = PrometheusTextfile::new(&dir, "service.prom");
        let err = file.write_raw_sync(b"demo_metric 1\n").unwrap_err();
        assert_ne!(err.kind(), std::io::ErrorKind::NotFound);
        assert_eq!(dir_entries(&dir), vec!["service.prom".to_owned()]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
