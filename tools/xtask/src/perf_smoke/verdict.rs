//! 同一轮里 kxed 与对照实现的比值：机器快慢同时作用于两边，比值比绝对吞吐稳定，能在任何开发机上判回退。
//! 比值方向统一为「对照 / kxed」，越大说明 kxed 越慢；不超过上限（含等于）为 PASS。

use serde_json::Value;

/// 上限取 HEAD 在本机连续 3 次运行的中位数乘 1.5，原始值见引入它们的 commit。
pub(crate) const CEILINGS: &[(&str, f64)] = &[
    ("B1", 0.0437),
    ("B2", 1.990),
    ("B3", 0.0972),
    ("F1", 0.936),
    ("S1", 8.449),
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
pub(crate) fn gates(stdout: &str) -> Vec<Ratio> {
    let mut host = None;
    let mut rates = Vec::new();
    for line in stdout.lines() {
        let mut words = line.split_whitespace();
        match (words.next(), words.next()) {
            (Some("B0"), Some(value)) => host = rate(value.strip_prefix("host_round_trip=")),
            (Some(name @ ("B1" | "B2" | "B3")), Some(value)) => {
                rates.extend(rate(Some(value)).map(|value| (name.to_owned(), value)))
            }
            (Some("F1"), _) => {
                let value = line
                    .split_whitespace()
                    .find_map(|word| word.strip_prefix("rate="));
                rates.extend(rate(value).map(|value| ("F1".to_owned(), value)));
            }
            _ => {}
        }
    }
    let Some(host) = host else {
        return Vec::new();
    };
    rates
        .into_iter()
        .map(|(name, value)| Ratio {
            basis: format!("B0 host round trip / {name}"),
            name,
            value: host / value,
        })
        .collect()
}

fn rate(value: Option<&str>) -> Option<f64> {
    value?.trim_end_matches("/s").parse().ok()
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

/// 每个上限都要有对应的测量；缺测量或不是有限数都判 FAIL，不能因为没测到而通过。
pub(crate) fn judge(ratios: &[Ratio], ceilings: &[(&str, f64)]) -> (bool, Vec<String>) {
    let mut passed = true;
    let mut lines = Vec::new();
    for (name, ceiling) in ceilings {
        match ratios.iter().find(|ratio| ratio.name == *name) {
            Some(ratio) if ratio.value.is_finite() && ratio.value <= *ceiling => {
                lines.push(format!(
                    "PASS {name} {} = {:.4} <= {ceiling}",
                    ratio.basis, ratio.value
                ))
            }
            Some(ratio) => {
                passed = false;
                lines.push(format!(
                    "FAIL {name} {} = {:.4} > {ceiling}",
                    ratio.basis, ratio.value
                ));
            }
            None => {
                passed = false;
                lines.push(format!("FAIL {name} was not measured"));
            }
        }
    }
    (passed, lines)
}
