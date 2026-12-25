//! 机型画像：S9、S13 的 B0 归一比值随机型与核数变化，只在校准画像上判 PASS 或 FAIL，其他画像记 UNKNOWN。
//! 画像取自 `kxed-surfaces` 的 `SURFACES_HOST` 行，S16 每操作 CPU 由 `benchmark/src/bin/surfaces/budgets.rs` 按同一画像核对。

use super::report::Check;
use super::verdict::HOST_NORMALISED;
use serde_json::Value;

/// (os, arch, 逻辑核数, 机型)：`verdict::CEILINGS` 的校准画像，与 `87ebe624` 校准记录的主机一致。
pub(crate) const CALIBRATED: (&str, &str, u64, &str) = ("macos", "aarch64", 18, "Mac17,6");
/// `verdict::ONE_VCPU_CEILINGS` 的校准画像：OrbStack 容器限 1 个 CPU，容器里读不到 DMI，机型记 `unknown`。
pub(crate) const ONE_VCPU_CALIBRATED: (&str, &str, u64, &str) = ("linux", "aarch64", 1, "unknown");

pub(crate) type Reference = (&'static str, &'static str, u64, &'static str);

#[derive(Debug, PartialEq)]
pub(crate) struct Profile {
    pub os: String,
    pub arch: String,
    pub cpus: u64,
    pub product: String,
}

impl Profile {
    fn describe(&self) -> String {
        format!(
            "{}/{}/{} vCPU/{}",
            self.product, self.arch, self.cpus, self.os
        )
    }

    fn matches(&self, (os, arch, cpus, product): Reference) -> bool {
        self.os == os && self.arch == arch && self.cpus == cpus && self.product == product
    }
}

fn describe_reference((os, arch, cpus, product): Reference) -> String {
    format!("{product}/{arch}/{cpus} vCPU/{os}")
}

/// 取第一行 `SURFACES_HOST`；字段不全时当作没有画像。
pub(crate) fn measured(stdout: &str) -> Option<Profile> {
    let line: Value = stdout
        .lines()
        .find_map(|line| line.strip_prefix("SURFACES_HOST "))
        .and_then(|json| serde_json::from_str(json).ok())?;
    let text = |name: &str| line[name].as_str().map(str::to_owned);
    Some(Profile {
        os: text("os")?,
        arch: text("arch")?,
        cpus: line["cpus"].as_u64()?,
        product: text("product")?,
    })
}

/// 在 `reference` 画像上返回 None；画像不符或缺画像时返回写进 UNKNOWN 行的原因。
pub(crate) fn mismatch(profile: Option<&Profile>, reference: Reference) -> Option<String> {
    match profile {
        Some(profile) if profile.matches(reference) => None,
        Some(profile) => Some(format!(
            "machine profile {} differs from the calibrated {}",
            profile.describe(),
            describe_reference(reference)
        )),
        None => Some("kxed-surfaces printed no SURFACES_HOST".to_owned()),
    }
}

/// 记录里的画像一行，校准时据此核对机型。缺 `SURFACES_HOST` 判 FAIL：说明 bench binary 不是同一版本。
pub(crate) fn check(profile: Option<&Profile>, reference: Reference) -> Check {
    Check {
        verdict: if profile.is_some() { "INFO" } else { "FAIL" },
        name: "machine profile".to_owned(),
        measured: profile.map_or("not measured".to_owned(), Profile::describe),
        limit: format!("calibrated on {}", describe_reference(reference)),
        basis: "SURFACES_HOST".to_owned(),
    }
}

/// 画像不符时，B0 归一比值的 PASS 或 FAIL 改记 UNKNOWN；同轮对照比值与没测到的项照常判定。
pub(crate) fn host_bound(checks: &mut [Check], mismatch: Option<&str>) {
    if mismatch.is_none() {
        return;
    }
    checks
        .iter_mut()
        .filter(|check| {
            HOST_NORMALISED.contains(&check.name.as_str()) && check.measured != "not measured"
        })
        .for_each(|check| check.verdict = "UNKNOWN");
}

#[cfg(test)]
mod tests {
    use super::super::report::budget_checks;
    use super::super::unknown_items;
    use super::super::verdict::{CEILINGS, Ratio, judge};
    use super::*;

    const HOST: &str = r#"SURFACES_CONFIG ns=[1] repetitions=3 warmup_ms=300 window_ms=2000 launcher=local launcher_settings=null
SURFACES_HOST {"arch":"aarch64","cpus":18,"launcher":"local","os":"macos","product":"Mac17,6"}
"#;

    fn ratios(scale: f64) -> Vec<Ratio> {
        CEILINGS
            .iter()
            .map(|(name, ceiling)| Ratio {
                name: (*name).to_owned(),
                value: ceiling * scale,
                basis: "control / kxed".to_owned(),
            })
            .collect()
    }

    fn verdicts(checks: &[Check]) -> Vec<(&str, &str)> {
        checks
            .iter()
            .map(|check| (check.name.as_str(), check.verdict))
            .collect()
    }

    #[test]
    fn the_calibration_machine_judges_every_ratio() {
        let profile = measured(HOST).expect("SURFACES_HOST parses");
        assert_eq!(mismatch(Some(&profile), CALIBRATED), None);
        let mut checks = judge(&ratios(2.0), CEILINGS);
        host_bound(&mut checks, mismatch(Some(&profile), CALIBRATED).as_deref());
        assert!(
            checks.iter().all(|check| check.verdict == "FAIL"),
            "{:?}",
            verdicts(&checks)
        );
        let row = check(Some(&profile), CALIBRATED);
        assert_eq!(
            row.line(),
            "INFO machine profile SURFACES_HOST: Mac17,6/aarch64/18 vCPU/macos (calibrated on Mac17,6/aarch64/18 vCPU/macos)"
        );
    }

    #[test]
    fn another_core_count_or_model_leaves_b0_normalised_ratios_unknown() {
        let variants = [
            HOST.replace(r#""cpus":18"#, r#""cpus":8"#),
            HOST.replace("Mac17,6", "Mac14,5"),
            HOST.replace("macos", "linux"),
        ];
        for stdout in variants {
            let profile = measured(&stdout).expect("SURFACES_HOST parses");
            let reason = mismatch(Some(&profile), CALIBRATED).expect("not the calibration machine");
            assert!(
                reason.contains("calibrated Mac17,6/aarch64/18 vCPU/macos"),
                "{reason}"
            );
            for scale in [0.5, 2.0] {
                let mut checks = judge(&ratios(scale), CEILINGS);
                host_bound(&mut checks, Some(&reason));
                let same_round = if scale > 1.0 { "FAIL" } else { "PASS" };
                for (name, verdict) in verdicts(&checks) {
                    let expected = if HOST_NORMALISED.contains(&name) {
                        "UNKNOWN"
                    } else {
                        same_round
                    };
                    assert_eq!(
                        verdict,
                        expected,
                        "{name} at {scale}x on {}",
                        profile.describe()
                    );
                }
            }
            assert_eq!(
                check(Some(&profile), CALIBRATED).measured,
                profile.describe()
            );
        }
    }

    #[test]
    fn the_one_vcpu_container_and_the_host_are_each_others_mismatch() {
        let container = HOST
            .replace(r#""cpus":18"#, r#""cpus":1"#)
            .replace("macos", "linux")
            .replace("Mac17,6", "unknown");
        let container = measured(&container).expect("SURFACES_HOST parses");
        let host = measured(HOST).expect("SURFACES_HOST parses");
        assert_eq!(mismatch(Some(&container), ONE_VCPU_CALIBRATED), None);
        assert!(mismatch(Some(&container), CALIBRATED).is_some());
        let reason =
            mismatch(Some(&host), ONE_VCPU_CALIBRATED).expect("18 cores is not the container");
        assert!(
            reason.contains("calibrated unknown/aarch64/1 vCPU/linux"),
            "{reason}"
        );
    }

    #[test]
    fn a_missing_profile_fails_and_unmeasured_ratios_still_fail() {
        let without = "SURFACES PASS\n";
        assert_eq!(measured(without), None);
        assert_eq!(
            measured("SURFACES_HOST {\"os\":\"macos\"}\n"),
            None,
            "缺字段不算画像"
        );
        assert_eq!(
            check(None, CALIBRATED).line(),
            "FAIL machine profile was not measured"
        );
        let reason =
            mismatch(None, CALIBRATED).expect("no profile is never the calibration machine");
        let mut checks = judge(&[], CEILINGS);
        host_bound(&mut checks, Some(&reason));
        assert!(
            checks.iter().all(|check| check.verdict == "FAIL"),
            "没测到的 S9、S13 不因画像不符改记 UNKNOWN"
        );
    }

    #[test]
    fn unjudged_ratios_and_budgets_keep_the_smoke_from_passing() {
        let budget = r#"SURFACE_BUDGET {"surface":"S16","key":"cpu_us_per_op","median":9.0,"ceiling":20.0,"verdict":"UNKNOWN"}
"#;
        let mut calibrated = judge(&ratios(0.5), CEILINGS);
        host_bound(&mut calibrated, None);
        assert!(unknown_items(&calibrated).is_empty());
        let mut elsewhere = judge(&ratios(0.5), CEILINGS);
        host_bound(&mut elsewhere, Some("machine profile differs"));
        elsewhere.extend(budget_checks(budget, &["S16"]));
        let mut expected: Vec<String> = CEILINGS
            .iter()
            .filter(|(name, _)| HOST_NORMALISED.contains(name))
            .map(|(name, _)| (*name).to_owned())
            .collect();
        expected.push("S16 cpu_us_per_op".to_owned());
        assert_eq!(unknown_items(&elsewhere), expected);
    }

    #[test]
    fn an_unknown_ratio_line_does_not_claim_a_relation_to_the_ceiling() {
        let mut checks = judge(&ratios(2.0), &[("S9", 2.681)]);
        host_bound(&mut checks, Some("machine profile differs"));
        assert_eq!(
            checks[0].line(),
            "UNKNOWN S9 control / kxed = 5.3620 (not judged against 2.681 on this machine profile)"
        );
    }
}
