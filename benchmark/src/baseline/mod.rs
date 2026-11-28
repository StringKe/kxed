//! 机器可读的测量记录与基线比较：`KXED_BENCH_RECORD` 写出本次结果，`KXED_BENCH_BASELINE` 读取上次被接受的结果并按方向与容差判定回退。
//! 文件格式与提交时机见 `benchmark/README.md`。

mod host;
#[cfg(test)]
mod tests;

pub use host::HostProfile;

use kxed::prelude::{Deserialize, Serialize};
use kxed::serde_json::{self, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub const FORMAT: u32 = 1;
const RECORD: &str = "KXED_BENCH_RECORD";
const BASELINE: &str = "KXED_BENCH_BASELINE";
const TOLERANCE: &str = "KXED_BENCH_BASELINE_TOLERANCE";
const REVISION: &str = "KXED_BENCH_REVISION";
const DEFAULT_TOLERANCE: f64 = 0.10;
const TOLERANCE_RANGE: std::ops::RangeInclusive<f64> = 0.01..=0.50;
/// 容差端点按通过处理，浮点除法的末位误差不能把恰好 0.90 倍判成失败。
const EPSILON: f64 = 1e-9;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Better {
    Higher,
    Lower,
    /// 噪声大于可判定幅度的指标只记录，不参与判定。
    Info,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Metric {
    pub name: String,
    pub unit: String,
    pub value: f64,
    pub better: Better,
    /// 比值类指标与硬件无关，画像不同的基线也能判定。
    pub host_independent: bool,
}

impl Metric {
    fn new(name: impl Into<String>, unit: &str, value: f64, better: Better) -> Self {
        Self {
            name: name.into(),
            unit: unit.to_string(),
            value,
            better,
            host_independent: false,
        }
    }

    pub fn higher(name: impl Into<String>, unit: &str, value: f64) -> Self {
        Self::new(name, unit, value, Better::Higher)
    }

    pub fn lower(name: impl Into<String>, unit: &str, value: f64) -> Self {
        Self::new(name, unit, value, Better::Lower)
    }

    pub fn info(name: impl Into<String>, unit: &str, value: f64) -> Self {
        Self::new(name, unit, value, Better::Info)
    }

    pub fn host_independent(mut self) -> Self {
        self.host_independent = true;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub format: u32,
    pub tool: String,
    /// 改变测量含义的运行参数（backend、轮询间隔、launcher 种类）；不同 scope 的记录不可互比。
    pub scope: BTreeMap<String, String>,
    pub revision: Option<String>,
    pub recorded_at_ms: u64,
    pub host: HostProfile,
    pub metrics: Vec<Metric>,
}

impl Report {
    pub fn new(tool: &str, host: HostProfile, metrics: Vec<Metric>) -> Self {
        Self {
            format: FORMAT,
            tool: tool.to_string(),
            scope: BTreeMap::new(),
            revision: std::env::var(REVISION)
                .ok()
                .filter(|value| !value.is_empty()),
            recorded_at_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_millis() as u64),
            host,
            metrics,
        }
    }

    pub fn scope(mut self, key: &str, value: impl ToString) -> Self {
        self.scope.insert(key.to_string(), value.to_string());
        self
    }
}

/// 比较结果：`lines` 是逐项的 `BASELINE {json}` 输出，`failures` 非空即本次运行失败。
#[derive(Debug, Default)]
pub struct Comparison {
    pub lines: Vec<String>,
    pub failures: Vec<String>,
}

/// 按环境变量写记录、比较基线，返回比较失败项；配置或文件错误返回 Err，调用方同样按失败处理。
pub fn finish(report: &Report) -> Result<Vec<String>, String> {
    if let Some(path) = env_path(RECORD) {
        let encoded = serde_json::to_string_pretty(report).map_err(|error| error.to_string())?;
        std::fs::write(&path, encoded + "\n")
            .map_err(|error| format!("could not write {RECORD}={path}: {error}"))?;
        println!(
            "BASELINE_RECORD {}",
            json!({"tool": report.tool, "path": path})
        );
    }
    let Some(path) = env_path(BASELINE) else {
        return Ok(Vec::new());
    };
    let tolerance = tolerance(std::env::var(TOLERANCE).ok().as_deref())?;
    let source = std::fs::read_to_string(&path)
        .map_err(|error| format!("could not read {BASELINE}={path}: {error}"))?;
    let baseline: Report = serde_json::from_str(&source)
        .map_err(|error| format!("{BASELINE}={path} is not a baseline record: {error}"))?;
    let comparison = compare(&baseline, report, tolerance)?;
    for line in &comparison.lines {
        println!("{line}");
    }
    Ok(comparison.failures)
}

fn env_path(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

pub fn tolerance(raw: Option<&str>) -> Result<f64, String> {
    let Some(raw) = raw.filter(|value| !value.is_empty()) else {
        return Ok(DEFAULT_TOLERANCE);
    };
    let value: f64 = raw
        .trim()
        .parse()
        .map_err(|_| format!("{TOLERANCE}={raw} is not a number"))?;
    if !TOLERANCE_RANGE.contains(&value) {
        return Err(format!("{TOLERANCE}={raw} must be within 0.01..=0.50"));
    }
    Ok(value)
}

pub fn compare(baseline: &Report, current: &Report, tolerance: f64) -> Result<Comparison, String> {
    if baseline.format != FORMAT {
        return Err(format!(
            "baseline format {} is not {FORMAT}",
            baseline.format
        ));
    }
    if baseline.tool != current.tool {
        return Err(format!(
            "baseline was recorded by {} but this run is {}",
            baseline.tool, current.tool
        ));
    }
    if baseline.scope != current.scope {
        return Err(format!(
            "baseline scope {:?} differs from this run {:?}; record a baseline for this scope",
            baseline.scope, current.scope
        ));
    }
    let same_host = baseline.host == current.host;
    let mut comparison = Comparison::default();
    for metric in &current.metrics {
        let Some(previous) = baseline
            .metrics
            .iter()
            .find(|candidate| candidate.name == metric.name)
        else {
            comparison.lines.push(line(json!({"metric": metric.name, "unit": metric.unit, "current": metric.value, "verdict": "INFO", "reason": "no baseline value"})));
            continue;
        };
        let ratio = metric.value / previous.value;
        let comparable = previous.value > 0.0 && ratio.is_finite();
        let verdict = if !same_host && !metric.host_independent {
            "UNKNOWN"
        } else if metric.better == Better::Info {
            "INFO"
        } else if !comparable {
            comparison.failures.push(format!(
                "{}: {} vs baseline {} cannot be compared",
                metric.name, metric.value, previous.value
            ));
            "FAIL"
        } else if (metric.better == Better::Higher && ratio < 1.0 - tolerance - EPSILON)
            || (metric.better == Better::Lower && ratio > 1.0 + tolerance + EPSILON)
        {
            comparison.failures.push(format!(
                "{} {:.3} {} vs baseline {:.3} ({ratio:.3}x, {:?} is better, tolerance {tolerance})",
                metric.name, metric.value, metric.unit, previous.value, metric.better
            ));
            "FAIL"
        } else {
            "PASS"
        };
        comparison.lines.push(line(json!({
            "metric": metric.name,
            "unit": metric.unit,
            "current": metric.value,
            "baseline": previous.value,
            "ratio": ratio,
            "better": metric.better,
            "verdict": verdict,
        })));
    }
    for previous in &baseline.metrics {
        if !current
            .metrics
            .iter()
            .any(|metric| metric.name == previous.name)
        {
            comparison.lines.push(line(json!({"metric": previous.name, "baseline": previous.value, "verdict": "INFO", "reason": "not measured in this run"})));
        }
    }
    if !same_host {
        comparison.failures.push(format!(
            "baseline host differs: {} vs {}; record a new baseline on this host",
            baseline.host, current.host
        ));
    }
    Ok(comparison)
}

/// 离线比较两份已保存的记录，判定与运行时的 `KXED_BENCH_BASELINE` 比较相同。
pub fn compare_files(
    baseline: &Path,
    current: &Path,
    tolerance: f64,
) -> Result<Comparison, String> {
    let read = |path: &Path| -> Result<Report, String> {
        let source = std::fs::read_to_string(path)
            .map_err(|error| format!("could not read {}: {error}", path.display()))?;
        let report: Report = serde_json::from_str(&source)
            .map_err(|error| format!("{} is not a baseline record: {error}", path.display()))?;
        if report.format != FORMAT {
            return Err(format!(
                "{} has format {}, not {FORMAT}",
                path.display(),
                report.format
            ));
        }
        Ok(report)
    };
    compare(&read(baseline)?, &read(current)?, tolerance)
}

fn line(value: serde_json::Value) -> String {
    format!("BASELINE {value}")
}
