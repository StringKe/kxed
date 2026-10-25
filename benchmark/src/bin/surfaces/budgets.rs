//! 每事件成本上限，取值与依据见 `docs/BENCH.md` 第 3.9 节。判定输入是 N=1 kxed 各轮 worker 报告的 extras 中位数。
//! 字节由渲染结果决定、与硬件无关，任何放置都判定；耗时与 CPU 上限是校准机型上的绝对值，换机型或核数后记 UNKNOWN。

use crate::thresholds::Verdict;
use kxed::serde_json::json;
use kxed_bench::baseline::HostProfile;
use std::collections::BTreeMap;

/// (os, arch, 逻辑核数, 机型, launcher)：耗时与 CPU 上限的校准环境，S16 与 S24 各自的校准记录见 `docs/BENCH.md` 第 3.9 节。
const TIME_REFERENCE: (&str, &str, usize, &str, &str) =
    ("macos", "aarch64", 18, "Mac17,6", "local");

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
    micros("sort_server_us", 10_500.0),
    micros("page_server_us", 10_500.0),
    micros("filter_server_us", 10_500.0),
    bytes("sort_bytes", 101_600.0),
    bytes("page_bytes", 104_400.0),
    bytes("filter_bytes", 101_700.0),
];

/// 测量窗口内进程 CPU 除以完成数；S16 的客户端在同一进程，这个值含客户端收发帧的 CPU。
pub(crate) const CPU_PER_OP: &str = "cpu_us_per_op";

const S16_CPU_CEILING: f64 = 72.6;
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
    let (os, arch, cpus, product, launcher) = TIME_REFERENCE;
    if measured.os == os
        && measured.arch == arch
        && measured.cpus == cpus
        && measured.product == product
        && host.launcher == launcher
    {
        return None;
    }
    Some(format!("hosts are {}/{}/{}/{} vCPU via {}; per-event time ceilings are calibrated on {os}/{arch}/{product}/{cpus} vCPU via {launcher}", measured.os, measured.arch, measured.product, measured.cpus, host.launcher))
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
            product: "Mac17,6".to_string(),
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
    fn another_apple_silicon_model_or_core_count_leaves_time_unjudged() {
        let fewer_cores = reference().with_cpus(8);
        let other_model = HostProfile {
            product: "Mac14,5".to_string(),
            ..reference()
        };
        let mut slower = run(1.0);
        for key in ["sort_server_us", "page_server_us", "filter_server_us"] {
            slower.insert(key.to_string(), 2.0 * 10_500.0);
        }
        let slower = [slower];
        for host in [fewer_cores, other_model] {
            let Verdict::Unknown(reason) = check("S24", &slower, &host) else {
                panic!("an uncalibrated machine must not judge time: {host}");
            };
            assert!(reason.contains("Mac17,6/18 vCPU"), "{reason}");
            let Verdict::Checked(failures) = check("S24", &[run(2.0)], &host) else {
                panic!("bytes are judged on every machine: {host}");
            };
            assert_eq!(failures.len(), 3, "only the byte budgets fail");
        }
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
