//! 同一轮里 kxed 与对照实现的比值：机器快慢同时作用于两边，比值比绝对吞吐稳定，能在任何开发机上判回退。
//! 比值方向统一为「对照 / kxed」，越大说明 kxed 越慢；不超过上限（含等于）为 PASS。

use super::report::Check;
use serde_json::Value;

/// 上限取 HEAD 在本机连续 3 次运行的中位数乘 1.5；S2 单轮波动达 1.65 倍，取 3 次最大值乘 1.5。
/// 取值依据见 `docs/BENCH.md` 第 3.10 节，原始值见其中链接的校准记录。
pub(crate) const CEILINGS: &[(&str, f64)] = &[
    ("B1", 0.0437),
    ("B2", 1.990),
    ("B3", 0.0972),
    ("F1", 0.936),
    ("F1d", 80.3),
    ("S2-16K", 2.343),
    ("S1", 8.449),
    ("S2", 1.615),
    ("S3", 1.636),
    ("S5", 1.611),
    ("S7", 1.659),
    ("S10", 2.000),
    ("S15", 4.127),
];

#[derive(Debug, PartialEq)]
pub(crate) struct Ratio {
    pub name: String,
    pub value: f64,
    pub basis: String,
}

/// `B0 host_round_trip` 是同一进程里裸 tokio 的往返速率；B1 至 B3 与 F1 内存 Task 速率都按它归一。
/// F1d 受提交 fsync 支配，按同轮 F1 内存 Task 归一，比值只反映 SQLite 持久路径相对内存路径的成本。
pub(crate) fn gates(stdout: &str) -> Vec<Ratio> {
    let mut host = None;
    let mut memory = None;
    let mut durable = None;
    let mut rates = Vec::new();
    for line in stdout.lines() {
        let mut words = line.split_whitespace();
        let rate_word = || {
            line.split_whitespace()
                .find_map(|word| word.strip_prefix("rate="))
        };
        match (words.next(), words.next()) {
            (Some("B0"), Some(value)) => host = rate(value.strip_prefix("host_round_trip=")),
            (Some(name @ ("B1" | "B2" | "B3")), Some(value)) => {
                rates.extend(rate(Some(value)).map(|value| (name.to_owned(), value)))
            }
            (Some("F1"), _) => memory = rate(rate_word()),
            (Some("F1d"), _) => durable = rate(rate_word()),
            _ => {}
        }
    }
    let Some(host) = host else {
        return Vec::new();
    };
    rates.extend(memory.map(|value| ("F1".to_owned(), value)));
    let mut ratios: Vec<Ratio> = rates
        .into_iter()
        .map(|(name, value)| Ratio {
            basis: format!("B0 host round trip / {name}"),
            name,
            value: host / value,
        })
        .collect();
    if let (Some(memory), Some(durable)) = (memory, durable) {
        ratios.push(Ratio {
            name: "F1d".to_owned(),
            value: memory / durable,
            basis: "F1 memory Task / F1d SQLite Task".to_owned(),
        });
    }
    ratios
}

fn rate(value: Option<&str>) -> Option<f64> {
    value?.trim_end_matches("/s").parse().ok()
}

/// 多次运行的同名比值取中位数，名称按首次出现的顺序保留。
pub(crate) fn medians(ratios: Vec<Ratio>) -> Vec<Ratio> {
    let mut grouped: Vec<(Ratio, Vec<f64>)> = Vec::new();
    for ratio in ratios {
        match grouped
            .iter_mut()
            .find(|(first, _)| first.name == ratio.name)
        {
            Some((_, values)) => values.push(ratio.value),
            None => {
                let value = ratio.value;
                grouped.push((ratio, vec![value]));
            }
        }
    }
    grouped
        .into_iter()
        .filter_map(|(ratio, values)| {
            Some(Ratio {
                value: median(values)?,
                ..ratio
            })
        })
        .collect()
}

fn median(mut values: Vec<f64>) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied()
}

pub(crate) const CHANNEL_PAYLOAD: u64 = 16_384;
pub(crate) const CHANNEL_WINDOW: u64 = 32;

/// 同一进程里交替运行的裸 TCP echo 与 Fabric session ask，各取 3 轮往返速率的中位数，比值为 TCP / Fabric。
pub(crate) fn channel(stdout: &str) -> Vec<Ratio> {
    let (mut tcp, mut fabric) = (Vec::new(), Vec::new());
    let samples = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("CHANNEL_SAMPLE "))
        .filter_map(|json| serde_json::from_str::<Value>(json).ok())
        .filter(|sample| {
            sample["payload_bytes"] == CHANNEL_PAYLOAD && sample["window"] == CHANNEL_WINDOW
        });
    for sample in samples {
        let Some(rate) = sample["round_trips_per_second"].as_f64() else {
            continue;
        };
        match sample["mode"].as_str() {
            Some("tcp") => tcp.push(rate),
            Some("fabric") => fabric.push(rate),
            _ => {}
        }
    }
    match (median(tcp), median(fabric)) {
        (Some(tcp), Some(fabric)) => vec![Ratio {
            name: "S2-16K".to_owned(),
            value: tcp / fabric,
            basis: format!("TCP / Fabric {CHANNEL_PAYLOAD}B window {CHANNEL_WINDOW}"),
        }],
        _ => Vec::new(),
    }
}

/// 取 N=1 下对照 mode 的 `ratio_vs_kxed`；每个面只有一个对照实现。
pub(crate) fn surfaces(stdout: &str) -> Vec<Ratio> {
    stdout
        .lines()
        .filter_map(|line| line.strip_prefix("SURFACE_SUMMARY "))
        .filter_map(|json| serde_json::from_str::<Value>(json).ok())
        .filter(|summary| summary["n"] == 1 && summary["mode"] != "kxed")
        .filter_map(|summary| {
            Some(Ratio {
                name: summary["surface"].as_str()?.to_owned(),
                value: summary["ratio_vs_kxed"].as_f64()?,
                basis: format!("{} / kxed", summary["mode"].as_str()?),
            })
        })
        .collect()
}

/// 没有对照实现的面（S16）按 `SURFACE_BUDGET` 判定：缺行或任一项 FAIL 都失败；耗时项在非 macOS arm64 主机上
/// 按 budgets.rs 的约定报 UNKNOWN，与 `kxed-surfaces` 自身一样不算失败。
pub(crate) fn budgets(stdout: &str, surfaces: &[&str]) -> Vec<String> {
    let lines: Vec<Value> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("SURFACE_BUDGET "))
        .filter_map(|json| serde_json::from_str(json).ok())
        .collect();
    let mut failures = Vec::new();
    for surface in surfaces {
        let own: Vec<_> = lines
            .iter()
            .filter(|line| line["surface"] == *surface)
            .collect();
        if own.is_empty() {
            failures.push(format!("{surface} reported no SURFACE_BUDGET"));
        }
        failures.extend(
            own.iter()
                .filter(|line| line["verdict"] != "PASS" && line["verdict"] != "UNKNOWN")
                .map(|line| {
                    let field = |name: &str| line[name].as_str().unwrap_or("missing").to_owned();
                    format!("{surface} budget {} is {}", field("key"), field("verdict"))
                }),
        );
    }
    failures
}

/// 只用于 `FAIL_RATE`：主机瞬时停顿只拖垮一次，稳定的吞吐回退每次都失败；竞态类合同缺陷不能这样表决。
pub(crate) fn majority_passed(failed_runs: usize, runs: usize) -> bool {
    failed_runs * 2 < runs
}

/// 整轮失败只来自预算面时才值得复跑那几面；别的面失败复跑预算面也救不回来。
pub(crate) fn only_budget_failures(stdout: &str, surfaces: &[&str]) -> bool {
    let mut failures = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("SURFACE_FAIL "))
        .peekable();
    failures.peek().is_some()
        && failures.all(|failure| {
            surfaces
                .iter()
                .any(|surface| failure.starts_with(&format!("{surface} ")))
        })
}

/// 每个上限都要有对应的测量；缺测量或不是有限数都判 FAIL，不能因为没测到而通过。
pub(crate) fn judge(ratios: &[Ratio], ceilings: &[(&str, f64)]) -> Vec<Check> {
    ceilings
        .iter()
        .map(|(name, ceiling)| {
            let ratio = ratios.iter().find(|ratio| ratio.name == *name);
            let within =
                ratio.is_some_and(|ratio| ratio.value.is_finite() && ratio.value <= *ceiling);
            Check {
                verdict: if within { "PASS" } else { "FAIL" },
                name: (*name).to_owned(),
                measured: ratio.map_or("not measured".to_owned(), |ratio| {
                    format!("{:.4}", ratio.value)
                }),
                limit: ceiling.to_string(),
                basis: ratio.map_or_else(String::new, |ratio| ratio.basis.clone()),
            }
        })
        .collect()
}
