use super::storage::RecorderState;
use super::summary::SummarySnapshot;
use metrics::Key;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Instant;

type LabelList = Vec<(String, String)>;

pub(super) fn sanitize_metric_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for (index, ch) in name.chars().enumerate() {
        let valid = match index {
            0 => ch.is_ascii_alphabetic() || ch == '_' || ch == ':',
            _ => ch.is_ascii_alphanumeric() || ch == '_' || ch == ':',
        };
        if valid {
            out.push(ch);
        } else if index == 0 && ch.is_ascii_digit() {
            out.push('_');
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        out.push('_');
    }
    out
}

fn sanitize_label_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for (index, ch) in name.chars().enumerate() {
        let valid = match index {
            0 => ch.is_ascii_alphabetic() || ch == '_',
            _ => ch.is_ascii_alphanumeric() || ch == '_',
        };
        if valid {
            out.push(ch);
        } else if index == 0 && ch.is_ascii_digit() {
            out.push('_');
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        out.push('_');
    }
    out
}

fn escape_label_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            other => out.push(other),
        }
    }
    out
}

fn escape_help(desc: &str) -> String {
    let mut out = String::with_capacity(desc.len());
    for ch in desc.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            other => out.push(other),
        }
    }
    out
}

fn extract_labels(key: &Key) -> LabelList {
    key.labels()
        .map(|label| {
            (
                sanitize_label_name(label.key()),
                escape_label_value(label.value()),
            )
        })
        .collect()
}

fn write_header(
    out: &mut String,
    name: &str,
    kind: &str,
    descriptions: &std::collections::HashMap<String, metrics::SharedString>,
) {
    if let Some(desc) = descriptions.get(name) {
        let _ = writeln!(out, "# HELP {name} {}", escape_help(desc.as_ref()));
    }
    let _ = writeln!(out, "# TYPE {name} {kind}");
}

fn write_sample(
    out: &mut String,
    name: &str,
    suffix: &str,
    labels: &[(String, String)],
    extra: Option<(&str, f64)>,
    value: impl std::fmt::Display,
) {
    out.push_str(name);
    out.push_str(suffix);
    if !labels.is_empty() || extra.is_some() {
        out.push('{');
        let mut first = true;
        for (key, val) in labels {
            if !first {
                out.push(',');
            }
            first = false;
            let _ = write!(out, "{key}=\"{val}\"");
        }
        if let Some((key, val)) = extra {
            if !first {
                out.push(',');
            }
            let _ = write!(out, "{key}=\"{val}\"");
        }
        out.push('}');
    }
    let _ = writeln!(out, " {value}");
}

pub(super) fn render_state(state: &RecorderState) -> String {
    let descriptions = state.descriptions.read();

    let mut counters: BTreeMap<String, BTreeMap<LabelList, u64>> = BTreeMap::new();
    for (key, slot) in state.counters.read().iter() {
        let name = sanitize_metric_name(key.name());
        counters
            .entry(name)
            .or_default()
            .insert(extract_labels(key), slot.load());
    }

    let mut gauges: BTreeMap<String, BTreeMap<LabelList, f64>> = BTreeMap::new();
    for (key, slot) in state.gauges.read().iter() {
        let name = sanitize_metric_name(key.name());
        gauges
            .entry(name)
            .or_default()
            .insert(extract_labels(key), slot.load());
    }

    let now = Instant::now();
    let histogram_entries: Vec<(Key, std::sync::Arc<super::storage::HistogramSlot>)> = state
        .histograms
        .read()
        .iter()
        .map(|(key, slot)| (key.clone(), std::sync::Arc::clone(slot)))
        .collect();
    let mut summaries: BTreeMap<String, BTreeMap<LabelList, SummarySnapshot>> = BTreeMap::new();
    for (key, slot) in histogram_entries {
        let name = sanitize_metric_name(key.name());
        summaries
            .entry(name)
            .or_default()
            .insert(extract_labels(&key), slot.snapshot(now));
    }

    let mut out = String::new();
    for (name, series) in counters {
        write_header(&mut out, &name, "counter", &descriptions);
        for (labels, value) in series {
            write_sample(&mut out, &name, "", &labels, None, value);
        }
        out.push('\n');
    }

    for (name, series) in gauges {
        write_header(&mut out, &name, "gauge", &descriptions);
        for (labels, value) in series {
            write_sample(&mut out, &name, "", &labels, None, value);
        }
        out.push('\n');
    }

    for (name, series) in summaries {
        write_header(&mut out, &name, "summary", &descriptions);
        for (labels, snap) in series {
            for (quantile, value) in snap.quantiles {
                write_sample(
                    &mut out,
                    &name,
                    "",
                    &labels,
                    Some(("quantile", quantile)),
                    value,
                );
            }
            write_sample(&mut out, &name, "_sum", &labels, None, snap.sum);
            write_sample(&mut out, &name, "_count", &labels, None, snap.count);
        }
        out.push('\n');
    }

    out
}
