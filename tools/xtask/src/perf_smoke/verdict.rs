//! 同一轮里 kxed 与对照实现的比值：机器快慢同时作用于两边，比值比绝对吞吐稳定，同轮对照比值在任何开发机上判定。
//! 按 B0 归一的 S9、S13 随核数变化，只在 `profile::CALIBRATED` 上判定，见 `profile.rs`。
//! 比值方向统一为「对照 / kxed」，越大说明 kxed 越慢；不超过上限（含等于）为 PASS。

use super::report::Check;
use serde_json::Value;

/// 取校准画像上 3 次运行的中位数乘 1.5（S2、S3、S9 取最大值乘 1.5），收紧不低于已知单次负载样本；逐轮放宽会累积吸收回退，放宽须先按 `benchmark/docs/BENCH.md` 第 3.10 节与锚点 revision 同机交替对照，未对照的项保持原值。
/// S9 的 2.681 取 `87ebe624` 3 次最大值乘 1.5，锚点对照见 `benchmark/docs/BENCH.md` 第 3.10 节 S9 一条。
/// S3/S3-secured/S25 2026-12-26 切换至裸 Tokio `raw` 对照并在自有 HTTP 层上于 `Mac17,6/18 vCPU` 3 轮实测：S3 `1.1121/1.0517/1.0932`（max×1.5=1.668）、S3-secured `0.9958/0.9874/1.0028`（med×1.5=1.494）、S25 `0.9947/1.0441/1.3156`（med×1.5=1.566），均按实测收紧重标。
pub(crate) const CEILINGS: &[(&str, f64)] = &[
    ("B1", 0.0437),
    ("B2", 1.710),
    ("B3", 0.0900),
    ("F1", 0.824),
    ("F1d", 98.9),
    ("S2-16K", 2.303),
    ("S1", 8.121),
    ("S2", 1.615),
    ("S3", 1.668),
    ("S3-secured", 1.494),
    ("S4-plain", 1.588),
    ("S4-secured", 1.592),
    ("S5", 1.445),
    ("S7", 1.466),
    ("S9", 2.681),
    ("S10", 1.846),
    ("S13", 0.421),
    ("S15", 4.081),
    ("S25", 1.566),
];

/// 有多个对照实现的面，比值按「面-对照」命名，同一面的几个比值才不会互相遮蔽。
const MULTI_CONTROL: [&str; 1] = ["S4"];
const SECURED_MODE: &str = "secured";
/// 1 vCPU 容器里的比值与本机多核不可比，在 `profile::ONE_VCPU_CALIBRATED` 上取 3 次中位数乘 1.25；S15、S25 只有 2 次有效样本，取较大值乘 1.25，依据见 BENCH 3.10 节「1 vCPU 容器冒烟」。
pub(crate) const ONE_VCPU_CEILINGS: &[(&str, f64)] = &[
    ("B1", 0.113),
    ("B2", 2.251),
    ("B3", 2.036),
    ("F1", 3.959),
    ("F1d", 243.1),
    ("S2-16K", 4.606),
    ("S1", 6.907),
    ("S2", 2.008),
    ("S3", 1.806),
    ("S3-secured", 1.615),
    ("S4-plain", 2.894),
    ("S4-secured", 1.445),
    ("S5", 1.777),
    ("S7", 1.703),
    ("S9", 5.566),
    ("S10", 4.868),
    ("S13", 1.177),
    ("S15", 1.734),
    ("S25", 1.835),
];
/// `--icount` 的每请求净增上限：探针名、相对 `S3/raw` 固定裸对照的净 Ir、净 I1 缺失；2026-12-26 切换至裸 Tokio `S3/raw`（9,048 Ir / 348.33 I1）后在容器实测取 1.1 倍重标，S9/kxed 与 S16/kxed I1 仍低于旧上限保持不放宽，依据见 BENCH 3.11 节。
pub(crate) const ICOUNT_CEILINGS: &[(&str, f64, f64)] = &[
    ("S3/kxed", 31_400.0, 2_220.0),
    ("S3/secured", 40_400.0, 2_610.0),
    ("S4/plain", 31_400.0, 2_230.0),
    ("S4/kxed", 101_300.0, 4_940.0),
    ("S4/secured", 111_800.0, 5_320.0),
    // S9 没有对照，是全进程每操作 Ir；dispatch 减去同一棵树的 `dispatch/tokio`，依据见 BENCH 3.11 节。
    ("S9/kxed", 39_500.0, 2_500.0),
    ("dispatch/kxed", 4_400.0, 330.0),
    ("S16/kxed", 199_200.0, 6_700.0),
];

/// 没有对照实现的面按同轮 B0 归一：B0 是单线程往返而面用多条客户端，比值随核数变化，只在校准画像上判定。
pub(crate) const HOST_NORMALISED: [&str; 2] = ["S9", "S13"];

#[derive(Debug, PartialEq)]
pub(crate) struct Ratio {
    pub name: String,
    pub value: f64,
    pub basis: String,
}

/// `B0 host_round_trip` 是同一进程里裸 tokio 的往返速率；B1 至 B3 与 F1 内存 Task 速率都按它归一。
/// F1d 受提交 fsync 支配，按同轮 F1 内存 Task 归一，比值只反映 SQLite 持久路径相对内存路径的成本。
pub(crate) fn gates(stdout: &str) -> Vec<Ratio> {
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
            (Some(name @ ("B1" | "B2" | "B3")), Some(value)) => {
                rates.extend(rate(Some(value)).map(|value| (name.to_owned(), value)))
            }
            (Some("F1"), _) => memory = rate(rate_word()),
            (Some("F1d"), _) => durable = rate(rate_word()),
            _ => {}
        }
    }
    let Some(host) = host_rate(stdout) else {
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

pub(crate) fn host_rate(stdout: &str) -> Option<f64> {
    stdout.lines().find_map(|line| {
        let value = line.strip_prefix("B0 host_round_trip=")?;
        rate(value.split_whitespace().next())
    })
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

fn single_process_summaries(stdout: &str) -> impl Iterator<Item = Value> + '_ {
    stdout
        .lines()
        .filter_map(|line| line.strip_prefix("SURFACE_SUMMARY "))
        .filter_map(|json| serde_json::from_str::<Value>(json).ok())
        .filter(|summary| summary["n"] == 1)
}

/// 取 N=1 下对照 mode 的 `ratio_vs_kxed`。
pub(crate) fn surfaces(stdout: &str) -> Vec<Ratio> {
    single_process_summaries(stdout)
        .filter(|summary| summary["mode"] != "kxed")
        .filter_map(|summary| {
            let surface = summary["surface"].as_str()?;
            let mode = summary["mode"].as_str()?;
            // secured 是 kxed 加 SecurityPlugin，不是对照：取倒数后越大说明安全栈越贵，与其他比值同向。
            if mode == SECURED_MODE {
                return Some(Ratio {
                    name: format!("{surface}-{mode}"),
                    value: 1.0 / summary["ratio_vs_kxed"].as_f64()?,
                    basis: format!("kxed / {mode}"),
                });
            }
            Some(Ratio {
                name: if MULTI_CONTROL.contains(&surface) {
                    format!("{surface}-{mode}")
                } else {
                    surface.to_owned()
                },
                value: summary["ratio_vs_kxed"].as_f64()?,
                basis: format!("{mode} / kxed"),
            })
        })
        .collect()
}

/// 3 次 `kxed-gates` 的 B0 中位数除以 N=1 kxed 吞吐中位数；方向与其他比值一致，越大说明 kxed 越慢。
pub(crate) fn host_normalised(hosts: Vec<f64>, stdout: &str) -> Vec<Ratio> {
    let Some(host) = median(hosts) else {
        return Vec::new();
    };
    single_process_summaries(stdout)
        .filter(|summary| summary["mode"] == "kxed")
        .filter_map(|summary| {
            let surface = summary["surface"].as_str()?;
            if !HOST_NORMALISED.contains(&surface) {
                return None;
            }
            Some(Ratio {
                name: surface.to_owned(),
                value: host / summary["median_ops_per_second"].as_f64()?,
                basis: format!("B0 host round trip / {surface} kxed"),
            })
        })
        .collect()
}

/// 没有对照实现的面（S16）按 `SURFACE_BUDGET` 判定：缺行或任一项 FAIL 都失败；每操作 CPU 在校准画像以外的主机上由 budgets.rs 报 UNKNOWN，不算失败，由 `mod.rs` 计入 `PERF_SMOKE UNKNOWN` 结论。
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

/// 预算与过载恢复只取一个短窗口，主机瞬时负载就能拖垮；整轮失败全来自这两类时返回要复跑的面，有任何别的失败返回 None：错误计数、setup、缺预算行与 goodput 塌陷不是窗口噪声，复跑救不回来。
pub(crate) fn retriable_surfaces(stdout: &str, budgeted: &[&str]) -> Option<Vec<String>> {
    let mut surfaces = Vec::new();
    for failure in stdout
        .lines()
        .filter_map(|line| line.strip_prefix("SURFACE_FAIL "))
    {
        let (surface, detail) = failure.split_once(' ')?;
        let budget_overrun = budgeted.contains(&surface) && is_budget_overrun(detail);
        if !budget_overrun && !detail.starts_with("overload: median recovery ") {
            return None;
        }
        if !surfaces.iter().any(|known| known == surface) {
            surfaces.push(surface.to_owned());
        }
    }
    (!surfaces.is_empty()).then_some(surfaces)
}

/// 对应 `kxed-surfaces` 的 `<key> median <x> exceeds the <y> ceiling`。
fn is_budget_overrun(detail: &str) -> bool {
    let words: Vec<&str> = detail.split(' ').collect();
    let number = |word: &&str| word.parse::<f64>().is_ok();
    matches!(
        words.as_slice(),
        [key, "median", median, "exceeds", "the", ceiling, "ceiling"]
            if !key.is_empty() && number(median) && number(ceiling)
    )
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
