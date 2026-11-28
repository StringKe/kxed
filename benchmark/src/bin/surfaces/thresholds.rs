//! ssh 多机放置（每实例一台 1 vCPU 主机）下的性能面门槛，取值与依据见 `benchmark/docs/BENCH.md` 第 3.9 节。
//! 门槛是在 c7gd.medium 上校准的绝对值，其他画像上判定没有意义，记 UNKNOWN 而不是 PASS。

use kxed::serde_json::json;
use kxed_bench::baseline::HostProfile;

/// (arch, vCPU, 机型)：门槛的校准环境。
const REFERENCE: (&str, usize, &str) = ("aarch64", 1, "c7gd.medium");

pub(crate) struct Threshold {
    pub n1_floor: f64,
    pub n10_ratio_floor: f64,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Verdict {
    Checked(Vec<String>),
    Unknown(String),
}

pub(crate) fn find(id: &str) -> Option<Threshold> {
    let (n1_floor, n10_ratio_floor) = match id {
        "S4" => (32_000.0, 9.0),
        "S5" => (59_000.0, 9.0),
        "S6" => (3_400.0, 7.0),
        "S7" => (89_000.0, 9.0),
        "S8" => (133_000.0, 9.0),
        "S9" => (49_000.0, 9.0),
        "S13" => (290_000.0, 9.0),
        "S16" => (21_000.0, 9.0),
        "S17" => (330_000.0, 9.0),
        "S18" => (14_000.0, 3.0),
        "S19" => (18_000.0, 9.0),
        _ => return None,
    };
    Some(Threshold {
        n1_floor,
        n10_ratio_floor,
    })
}

/// 本机与 docker 放置的 N 倍率受回环与核数约束，只有 ssh 放置到参照机型上才判定。
fn unsupported(host: &HostProfile) -> Option<String> {
    let measured = host.measured();
    let (arch, cpus, product) = REFERENCE;
    if host.launcher == "ssh"
        && measured.arch == arch
        && measured.cpus == cpus
        && measured.product == product
    {
        return None;
    }
    Some(format!(
        "hosts are {}/{} vCPU via {}; floors are calibrated on {product} via ssh",
        measured.product, measured.cpus, host.launcher
    ))
}

/// `medians` 是各 (N, 模式) 的吞吐中位数；只检查 kxed 模式，缺 N=10 档时跳过倍率。
pub(crate) fn check(id: &str, medians: &[(usize, &str, f64)], host: &HostProfile) -> Verdict {
    let Some(threshold) = find(id) else {
        return Verdict::Checked(Vec::new());
    };
    if let Some(reason) = unsupported(host) {
        println!(
            "SURFACE_THRESHOLD {}",
            json!({"surface": id, "verdict": "UNKNOWN", "reason": reason})
        );
        return Verdict::Unknown(reason);
    }
    let kxed = |n: usize| {
        medians
            .iter()
            .find(|(size, mode, _)| *size == n && *mode == "kxed")
            .map(|row| row.2)
    };
    let mut failures = Vec::new();
    let Some(n1) = kxed(1) else {
        return Verdict::Checked(failures);
    };
    if n1 < threshold.n1_floor {
        failures.push(format!(
            "{id} n=1 kxed {n1:.0}/s is below the {:.0}/s threshold",
            threshold.n1_floor
        ));
    }
    if let Some(n10) = kxed(10) {
        let ratio = n10 / n1;
        if ratio < threshold.n10_ratio_floor {
            failures.push(format!(
                "{id} n=10 ratio {ratio:.2} is below the {:.1} threshold",
                threshold.n10_ratio_floor
            ));
        }
    }
    Verdict::Checked(failures)
}

#[cfg(test)]
mod tests {
    use super::{check, Verdict};
    use kxed_bench::baseline::HostProfile;

    fn host(product: &str, cpus: usize) -> HostProfile {
        let worker = HostProfile {
            os: "linux".to_string(),
            arch: "aarch64".to_string(),
            cpus,
            product: product.to_string(),
            launcher: "ssh".to_string(),
            workers: None,
        };
        HostProfile::local()
            .with_launcher("ssh")
            .with_workers(worker)
    }

    fn failures(medians: &[(usize, &str, f64)]) -> usize {
        match check("S5", medians, &host("c7gd.medium", 1)) {
            Verdict::Checked(failures) => failures.len(),
            Verdict::Unknown(reason) => panic!("reference host judged UNKNOWN: {reason}"),
        }
    }

    #[test]
    fn floors_are_inclusive_and_ratio_needs_both_tiers() {
        assert_eq!(
            failures(&[(1, "kxed", 59_000.0), (10, "kxed", 531_000.0)]),
            0
        );
        assert_eq!(failures(&[(1, "kxed", 58_999.0), (10, "axum", 1.0)]), 1);
        assert_eq!(
            failures(&[(1, "kxed", 60_000.0), (10, "kxed", 539_000.0)]),
            1
        );
        assert_eq!(
            check("S1", &[(1, "kxed", 1.0)], &host("c7gd.medium", 1)),
            Verdict::Checked(Vec::new())
        );
    }

    #[test]
    fn other_hosts_are_unknown_instead_of_failing_or_passing() {
        let verdict = check("S5", &[(1, "kxed", 1.0)], &host("m7g.large", 2));
        let Verdict::Unknown(reason) = verdict else {
            panic!("a non-reference host must not be judged");
        };
        assert!(reason.contains("m7g.large/2 vCPU"), "{reason}");
        let local = HostProfile::local();
        assert!(matches!(
            check("S5", &[(1, "kxed", 1.0)], &local),
            Verdict::Unknown(_)
        ));
    }
}
