//! 每事件成本上限，取值与依据见 `docs/BENCH.md` 第 3.9 节。判定输入是 N=1 kxed 各轮 worker 报告的 extras 中位数。
//! 字节由渲染结果决定、与硬件无关，任何放置都判定；耗时与 CPU 上限在本机 macOS arm64 上校准，其他画像记 UNKNOWN。

use crate::thresholds::Verdict;
use kxed::serde_json::json;
use kxed_bench::baseline::HostProfile;
use std::collections::BTreeMap;

/// (os, arch, launcher)：耗时上限的校准环境。
const TIME_REFERENCE: (&str, &str, &str) = ("macos", "aarch64", "local");

struct Budget {
    key: &'static str,
    ceiling: f64,
    host_bound: bool,
}

const fn bytes(key: &'static str, ceiling: f64) -> Budget {
    Budget {
        key,
        ceiling,
        host_bound: false,
    }
}

const fn micros(key: &'static str, ceiling: f64) -> Budget {
    Budget {
        key,
        ceiling,
        host_bound: true,
    }
}

const S24: &[Budget] = &[
    micros("sort_server_us", 18_000.0),
    micros("page_server_us", 18_000.0),
    micros("filter_server_us", 18_000.0),
    bytes("sort_bytes", 106_500.0),
    bytes("page_bytes", 106_800.0),
    bytes("filter_bytes", 106_600.0),
];

/// 测量窗口内进程 CPU 除以完成数；S16 的客户端在同一进程，这个值含客户端收发帧的 CPU。
pub(crate) const CPU_PER_OP: &str = "cpu_us_per_op";

const S16_CPU_CEILING: f64 = 75.0;
const S16_BYTES_CEILING: f64 = 359.0;

const S16: &[Budget] = &[
    micros(CPU_PER_OP, S16_CPU_CEILING),
    bytes("morph_bytes_per_event", S16_BYTES_CEILING),
];

fn find(id: &str) -> &'static [Budget] {
    match id {
        "S16" => S16,
        "S24" => S24,
        _ => &[],
    }
}

fn time_unsupported(host: &HostProfile) -> Option<String> {
    let measured = host.measured();
    let (os, arch, launcher) = TIME_REFERENCE;
    if measured.os == os && measured.arch == arch && host.launcher == launcher {
        return None;
    }
    Some(format!("hosts are {}/{} via {}; per-event time ceilings are calibrated on {os}/{arch} via {launcher}", measured.os, measured.arch, host.launcher))
}

/// `runs` 是 N=1 kxed 每轮的 extras；缺键算失败，因为面没有报告它承诺的成本。
pub(crate) fn check(id: &str, runs: &[BTreeMap<String, f64>], host: &HostProfile) -> Verdict {
    let budgets = find(id);
    if budgets.is_empty() {
        return Verdict::Checked(Vec::new());
    }
    let unsupported = time_unsupported(host);
    let mut failures = Vec::new();
    for budget in budgets {
        let mut values: Vec<f64> = runs
            .iter()
            .filter_map(|extras| extras.get(budget.key).copied())
            .collect();
        if values.len() != runs.len() || values.is_empty() {
            failures.push(format!(
                "{id} did not report {} in every n=1 run",
                budget.key
            ));
            continue;
        }
        values.sort_by(f64::total_cmp);
        let median = values[values.len() / 2];
        let verdict = match (&unsupported, budget.host_bound) {
            (Some(_), true) => "UNKNOWN",
            _ if median > budget.ceiling => "FAIL",
            _ => "PASS",
        };
        println!(
            "SURFACE_BUDGET {}",
            json!({"surface": id, "key": budget.key, "median": median, "ceiling": budget.ceiling, "verdict": verdict})
        );
        if verdict == "FAIL" {
            failures.push(format!(
                "{id} {} median {median:.1} exceeds the {:.1} ceiling",
                budget.key, budget.ceiling
            ));
        }
    }
    match unsupported {
        Some(reason) if failures.is_empty() => Verdict::Unknown(reason),
        _ => Verdict::Checked(failures),
    }
}

#[cfg(test)]
mod tests {
    use super::{check, find};
    use crate::thresholds::Verdict;
    use kxed_bench::baseline::HostProfile;
    use std::collections::BTreeMap;

    fn reference() -> HostProfile {
        HostProfile {
            os: "macos".to_string(),
            arch: "aarch64".to_string(),
            cpus: 18,
            product: "Mac".to_string(),
            launcher: "local".to_string(),
            workers: None,
        }
    }

    fn run(scale: f64) -> BTreeMap<String, f64> {
        find("S24")
            .iter()
            .map(|budget| (budget.key.to_string(), budget.ceiling * scale))
            .collect()
    }

    #[test]
    fn ceilings_are_inclusive_on_the_median_run() {
        assert_eq!(
            check("S24", &[run(1.0), run(2.0), run(0.5)], &reference()),
            Verdict::Checked(Vec::new())
        );
        let Verdict::Checked(failures) =
            check("S24", &[run(1.5), run(2.0), run(0.5)], &reference())
        else {
            panic!("the calibration host must be judged");
        };
        assert_eq!(failures.len(), find("S24").len());
    }

    #[test]
    fn other_hosts_still_judge_bytes_and_missing_keys_fail() {
        let ssh = HostProfile {
            launcher: "ssh".to_string(),
            ..reference()
        };
        assert!(matches!(
            check("S24", &[run(1.0)], &ssh),
            Verdict::Unknown(_)
        ));
        let Verdict::Checked(failures) = check("S24", &[run(2.0)], &ssh) else {
            panic!("oversized responses fail on every host");
        };
        assert_eq!(failures.len(), 3);
        let Verdict::Checked(missing) = check("S24", &[BTreeMap::new()], &reference()) else {
            panic!("missing extras must fail");
        };
        assert_eq!(missing.len(), find("S24").len());
        assert_eq!(check("S1", &[], &reference()), Verdict::Checked(Vec::new()));
    }

    #[test]
    fn s16_judges_cpu_on_the_calibration_host_and_bytes_everywhere() {
        let within = BTreeMap::from([
            (super::CPU_PER_OP.to_string(), super::S16_CPU_CEILING),
            (
                "morph_bytes_per_event".to_string(),
                super::S16_BYTES_CEILING,
            ),
        ]);
        assert_eq!(
            check("S16", std::slice::from_ref(&within), &reference()),
            Verdict::Checked(Vec::new())
        );
        let mut slower = within;
        slower.insert(super::CPU_PER_OP.to_string(), super::S16_CPU_CEILING + 1.0);
        let slower = [slower];
        let Verdict::Checked(failures) = check("S16", &slower, &reference()) else {
            panic!("the calibration host judges CPU per event");
        };
        assert_eq!(failures.len(), 1);
        let linux = HostProfile {
            os: "linux".to_string(),
            ..reference()
        };
        assert!(matches!(check("S16", &slower, &linux), Verdict::Unknown(_)));
        let mut larger = slower;
        larger[0].insert(
            "morph_bytes_per_event".to_string(),
            super::S16_BYTES_CEILING + 1.0,
        );
        let Verdict::Checked(failures) = check("S16", &larger, &linux) else {
            panic!("oversized replies fail on every host");
        };
        assert_eq!(failures.len(), 1);
    }

    #[test]
    fn s16_cpu_ceiling_separates_the_regression_from_the_fix() {
        let run = |cpu: f64| {
            BTreeMap::from([
                (super::CPU_PER_OP.to_string(), cpu),
                ("morph_bytes_per_event".to_string(), 327.0),
            ])
        };
        assert_eq!(
            check("S16", &[run(62.0)], &reference()),
            Verdict::Checked(Vec::new())
        );
        let Verdict::Checked(failures) = check("S16", &[run(86.6)], &reference()) else {
            panic!("the calibration host judges CPU per event");
        };
        assert_eq!(failures.len(), 1);
    }
}
