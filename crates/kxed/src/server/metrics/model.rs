//! 统一结构化指标模型（`MetricFamily` / `MetricSample` / `MetricsSnapshot`）：
//! 供 `/metrics`（Prometheus Exporter）与 OTLP 推送 Exporter 共用，避免上层再自写文本解析桥接。

#[cfg(feature = "otel")]
use std::collections::HashMap;

#[cfg(feature = "otel")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MetricKind {
    Counter,
    Gauge,
    Histogram,
    Summary,
    Untyped,
}

#[cfg(feature = "otel")]
pub(crate) type MetricLabels = Vec<(String, String)>;

#[cfg(feature = "otel")]
#[derive(Debug)]
pub(crate) struct MetricSample {
    /// 样本名去掉 family 名后的部分：`_bucket`、`_sum`、`_count` 或空。
    pub(crate) suffix: &'static str,
    pub(crate) labels: MetricLabels,
    pub(crate) value: f64,
}

#[cfg(feature = "otel")]
#[derive(Debug)]
pub(crate) struct MetricFamily {
    pub(crate) name: String,
    pub(crate) kind: MetricKind,
    pub(crate) help: String,
    pub(crate) samples: Vec<MetricSample>,
}

/// 一次指标采集的结构化快照，可同时服务于 Prometheus 文本导出与 OTLP 推送导出。
pub(crate) struct MetricsSnapshot {
    prometheus_text: String,
    #[cfg(feature = "otel")]
    families: Vec<MetricFamily>,
}

impl MetricsSnapshot {
    /// 从已采集的 Prometheus 文本构建统一快照；开启 `otel` 时一次结构化为 `Vec<MetricFamily>` 供 OTLP 导出复用。
    pub(crate) fn from_rendered(prometheus_text: String) -> Self {
        #[cfg(feature = "otel")]
        let families = parse_families(&prometheus_text);
        Self {
            prometheus_text,
            #[cfg(feature = "otel")]
            families,
        }
    }

    /// 以 Prometheus exposition 文本格式导出（`/metrics` 端点使用）。
    pub(crate) fn into_prometheus_text(self) -> String {
        self.prometheus_text
    }

    /// 以结构化 `MetricFamily` 切片导出（OTLP Exporter 使用）。
    #[cfg(feature = "otel")]
    pub(crate) fn families(&self) -> &[MetricFamily] {
        &self.families
    }
}

/// 将标准 Prometheus exposition 片段规整为结构化 `MetricFamily` 列表；解析不了的单行跳过。
#[cfg(feature = "otel")]
pub(crate) fn parse_families(text: &str) -> Vec<MetricFamily> {
    let mut families: Vec<MetricFamily> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut current: Option<usize> = None;
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if let Some(comment) = line.strip_prefix('#') {
            let mut words = comment.trim_start().splitn(3, ' ');
            let (Some(tag), Some(name)) = (words.next(), words.next()) else {
                continue;
            };
            let rest = words.next().unwrap_or_default();
            let slot = family_slot(&mut families, &mut index, name);
            match tag {
                "HELP" => families[slot].help = unescape(rest),
                "TYPE" => {
                    families[slot].kind = parse_kind(rest.trim());
                    current = Some(slot);
                }
                _ => {}
            }
            continue;
        }
        let Some((name, labels, value)) = parse_sample(line) else {
            continue;
        };
        let owner = current.filter(|&slot| belongs(&families[slot], name));
        let (slot, suffix) = match owner {
            Some(slot) => (slot, suffix_of(&families[slot].name, name)),
            None => (family_slot(&mut families, &mut index, name), ""),
        };
        families[slot].samples.push(MetricSample {
            suffix,
            labels,
            value,
        });
    }
    families
}

#[cfg(feature = "otel")]
fn family_slot(
    families: &mut Vec<MetricFamily>,
    index: &mut HashMap<String, usize>,
    name: &str,
) -> usize {
    *index.entry(name.to_owned()).or_insert_with(|| {
        families.push(MetricFamily {
            name: name.to_owned(),
            kind: MetricKind::Untyped,
            help: String::new(),
            samples: Vec::new(),
        });
        families.len() - 1
    })
}

#[cfg(feature = "otel")]
fn parse_kind(text: &str) -> MetricKind {
    match text {
        "counter" => MetricKind::Counter,
        "gauge" => MetricKind::Gauge,
        "histogram" => MetricKind::Histogram,
        "summary" => MetricKind::Summary,
        _ => MetricKind::Untyped,
    }
}

#[cfg(feature = "otel")]
fn belongs(family: &MetricFamily, sample: &str) -> bool {
    sample == family.name
        || matches!(family.kind, MetricKind::Histogram | MetricKind::Summary)
            && !suffix_of(&family.name, sample).is_empty()
}

#[cfg(feature = "otel")]
fn suffix_of(family: &str, sample: &str) -> &'static str {
    let Some(rest) = sample.strip_prefix(family) else {
        return "";
    };
    ["_bucket", "_sum", "_count"]
        .into_iter()
        .find(|suffix| rest == *suffix)
        .unwrap_or("")
}

#[cfg(feature = "otel")]
fn parse_sample(line: &str) -> Option<(&str, MetricLabels, f64)> {
    let name_end = line.find(['{', ' ', '\t'])?;
    let name = &line[..name_end];
    let mut rest = &line[name_end..];
    let mut labels = Vec::new();
    if let Some(body) = rest.strip_prefix('{') {
        let (parsed, after) = label_set(body)?;
        labels = parsed;
        rest = after;
    }
    let value = rest.split_whitespace().next()?.parse::<f64>().ok()?;
    Some((name, labels, value))
}

#[cfg(feature = "otel")]
fn label_set(mut body: &str) -> Option<(MetricLabels, &str)> {
    let mut labels = Vec::new();
    loop {
        body = body.trim_start_matches([' ', ',']);
        if let Some(after) = body.strip_prefix('}') {
            return Some((labels, after));
        }
        let (key, rest) = body.split_once('=')?;
        let mut value = String::new();
        let mut chars = rest.strip_prefix('"')?.char_indices();
        let end = loop {
            match chars.next()? {
                (at, '"') => break at,
                (_, '\\') => match chars.next()?.1 {
                    'n' => value.push('\n'),
                    other => value.push(other),
                },
                (_, other) => value.push(other),
            }
        };
        labels.push((key.trim().to_owned(), value));
        body = &rest[1 + end + 1..];
    }
}

#[cfg(feature = "otel")]
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(next) = chars.next() {
        if next == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(next);
        }
    }
    out
}
