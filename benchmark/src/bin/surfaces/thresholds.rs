//! ssh 多机放置（每实例一台 1 vCPU 主机）下的性能面门槛，取值与依据见 `docs/BENCH.md` 第 3.9 节。
//! 本机与 docker 放置的 N 倍率受回环与核数约束，门槛只在 ssh launcher 上判定。

pub(crate) struct Threshold {
    pub n1_floor: f64,
    pub n10_ratio_floor: f64,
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

/// `medians` 是各 (N, 模式) 的吞吐中位数；只检查 kxed 模式，缺 N=10 档时跳过倍率。
pub(crate) fn check(id: &str, medians: &[(usize, &str, f64)]) -> Vec<String> {
    let Some(threshold) = find(id) else {
        return Vec::new();
    };
    let kxed = |n: usize| {
        medians
            .iter()
            .find(|(size, mode, _)| *size == n && *mode == "kxed")
            .map(|row| row.2)
    };
    let mut failures = Vec::new();
    let Some(n1) = kxed(1) else {
        return failures;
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
    failures
}

#[cfg(test)]
mod tests {
    use super::check;

    #[test]
    fn floors_are_inclusive_and_ratio_needs_both_tiers() {
        assert!(check("S5", &[(1, "kxed", 59_000.0), (10, "kxed", 531_000.0)]).is_empty());
        assert_eq!(
            check("S5", &[(1, "kxed", 58_999.0), (10, "axum", 1.0)]).len(),
            1
        );
        assert_eq!(
            check("S5", &[(1, "kxed", 60_000.0), (10, "kxed", 539_000.0)]).len(),
            1
        );
        assert!(check("S1", &[(1, "kxed", 1.0)]).is_empty());
    }
}
