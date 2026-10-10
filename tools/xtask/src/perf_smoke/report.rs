//! 冒烟的逐项判定：每次 gates 运行的结局、比值与预算，打印到终端并交给 verify-all 写进记录。

use serde_json::Value;

/// 一次 `kxed-gates --single-process` 的结局。kxed-gates 把吞吐与时延门槛的失败打成 `FAIL_RATE`，
/// 结果、计数、顺序或准入不对打成 `FAIL_CONTRACT`；没有任何分类行的失败（崩溃、超时被杀）按合同失败处理。
#[derive(Debug, PartialEq)]
pub(crate) enum GateRun {
    Passed,
    RateOnly(Vec<String>),
    Contract(Vec<String>),
}

pub(crate) fn gate_run(exited_ok: bool, stdout: &str) -> GateRun {
    let prefixed = |prefix: &str| -> Vec<String> {
        stdout
            .lines()
            .filter_map(|line| line.strip_prefix(prefix))
            .map(str::to_owned)
            .collect()
    };
    let (rate, contract) = (prefixed("FAIL_RATE "), prefixed("FAIL_CONTRACT "));
    let marked = stdout.lines().any(|line| line == "GATES PASS");
    if exited_ok && marked && rate.is_empty() && contract.is_empty() {
        GateRun::Passed
    } else if !contract.is_empty() {
        GateRun::Contract(contract)
    } else if rate.is_empty() {
        GateRun::Contract(vec![
            "exited without GATES PASS and printed no FAIL_RATE line".to_owned(),
        ])
    } else {
        GateRun::RateOnly(rate)
    }
}

/// 记录里的一行判定：比值、预算或一次 gates 运行。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Check {
    pub verdict: &'static str,
    pub name: String,
    pub measured: String,
    pub limit: String,
    pub basis: String,
}

impl Check {
    pub(crate) fn line(&self) -> String {
        if self.verdict == "INFO" {
            return format!(
                "INFO {} {}: {} ({})",
                self.name, self.basis, self.measured, self.limit
            );
        }
        match self.measured.as_str() {
            "not measured" => format!("{} {} was not measured", self.verdict, self.name),
            measured if self.verdict == "UNKNOWN" => format!(
                "UNKNOWN {} {} = {measured} (not judged against {} on this machine profile)",
                self.name, self.basis, self.limit
            ),
            measured => {
                let relation = if self.verdict == "PASS" { "<=" } else { ">" };
                format!(
                    "{} {} {} = {measured} {relation} {}",
                    self.verdict, self.name, self.basis, self.limit
                )
            }
        }
    }
}

/// 一轮冒烟的全部判定与失败原因。
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Report {
    pub checks: Vec<Check>,
    pub failures: Vec<String>,
}

/// `rate_judged` 为假时（`--one-vcpu`）速率失败记 INFO：kxed-gates 的绝对速率门槛按多核机器定，1 vCPU 容器里
/// 多数不过，判 FAIL 会让真实回退与这个结构性失败分不开；`FAIL_CONTRACT` 在两种模式下都判 FAIL。
pub(crate) fn gate_check(ordinal: usize, run: &GateRun, rate_judged: bool) -> Check {
    let (verdict, measured) = match run {
        GateRun::Passed => ("PASS", "GATES PASS".to_owned()),
        GateRun::RateOnly(found) => (
            if rate_judged { "FAIL" } else { "INFO" },
            format!("FAIL_RATE {}", found.join("; ")),
        ),
        GateRun::Contract(found) => ("FAIL", format!("FAIL_CONTRACT {}", found.join("; "))),
    };
    let limit = if rate_judged {
        "FAIL_CONTRACT 0 次；FAIL_RATE 多数通过"
    } else {
        "FAIL_CONTRACT 0 次；1 vCPU 容器不判 FAIL_RATE"
    };
    Check {
        verdict,
        name: format!("kxed-gates run {ordinal}"),
        measured,
        limit: limit.to_owned(),
        basis: "kxed-gates --single-process".to_owned(),
    }
}

/// 速率门槛多数失败时的失败原因；`rate_judged` 为假时不判，返回 None。
pub(crate) fn rate_failure(failed_runs: usize, runs: usize, rate_judged: bool) -> Option<String> {
    (rate_judged && !super::verdict::majority_passed(failed_runs, runs)).then(|| {
        format!("kxed-gates --single-process missed a rate floor in {failed_runs} of {runs} runs")
    })
}

/// 被复跑的面各记一行 INFO，写明首轮失败原因：最终 PASS 来自复跑时，记录里要看得出来。
pub(crate) fn rerun_checks(first_run: &str, rerun: &[String]) -> Vec<Check> {
    rerun
        .iter()
        .map(|surface| {
            let reasons: Vec<&str> = first_run
                .lines()
                .filter_map(|line| line.strip_prefix("SURFACE_FAIL "))
                .filter_map(|failure| failure.split_once(' '))
                .filter(|(failed, _)| failed == surface)
                .map(|(_, detail)| detail)
                .collect();
            Check {
                verdict: "INFO",
                name: format!("rerun {surface}"),
                measured: reasons.join("; "),
                limit: "复跑一次，以复跑结果判定".to_owned(),
                basis: "首轮 SURFACE_FAIL".to_owned(),
            }
        })
        .collect()
}

/// 预算面每一项的中位数与上限；缺行记一条 FAIL。
pub(crate) fn budget_checks(stdout: &str, surfaces: &[&str]) -> Vec<Check> {
    let lines: Vec<Value> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("SURFACE_BUDGET "))
        .filter_map(|json| serde_json::from_str(json).ok())
        .collect();
    let mut checks = Vec::new();
    for surface in surfaces {
        let before = checks.len();
        for line in lines.iter().filter(|line| line["surface"] == *surface) {
            let number = |name: &str| {
                line[name]
                    .as_f64()
                    .map_or("missing".to_owned(), |value| format!("{value:.2}"))
            };
            checks.push(Check {
                verdict: match line["verdict"].as_str() {
                    Some("PASS") => "PASS",
                    Some("UNKNOWN") => "UNKNOWN",
                    _ => "FAIL",
                },
                name: format!("{surface} {}", line["key"].as_str().unwrap_or("missing")),
                measured: number("median"),
                limit: number("ceiling"),
                basis: "SURFACE_BUDGET median".to_owned(),
            });
        }
        if checks.len() == before {
            checks.push(Check {
                verdict: "FAIL",
                name: format!("{surface} SURFACE_BUDGET"),
                measured: "not measured".to_owned(),
                limit: "-".to_owned(),
                basis: "SURFACE_BUDGET median".to_owned(),
            });
        }
    }
    checks
}
