/// 一个功能开关在没有覆盖时的放量：全部打开、全部关闭，或按 scope 稳定分桶的百分比。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeatureRollout(Rollout);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rollout {
    All,
    None,
    Percent(u8),
}

impl FeatureRollout {
    pub const fn all() -> Self {
        Self(Rollout::All)
    }

    pub const fn none() -> Self {
        Self(Rollout::None)
    }

    /// `percent` 取 `0..=100`；超过 100 由预检与启动拒绝。同一个 scope 在同一个开关上总落在同一个桶里，放量从 10 调到 20 时已命中的 scope 保持打开。
    pub const fn percent(percent: u8) -> Self {
        Self(Rollout::Percent(percent))
    }

    pub const fn is_all(self) -> bool {
        matches!(self.0, Rollout::All)
    }

    pub const fn is_none(self) -> bool {
        matches!(self.0, Rollout::None)
    }

    pub const fn percent_value(self) -> Option<u8> {
        match self.0 {
            Rollout::Percent(percent) => Some(percent),
            Rollout::All | Rollout::None => None,
        }
    }

    /// `scope` 为空表示匿名请求：百分比放量没有可分桶的对象，按关闭处理。
    pub(crate) fn admits(self, feature: &str, scope: Option<&str>) -> bool {
        match (self.0, scope) {
            (Rollout::All, _) => true,
            (Rollout::None, _) | (Rollout::Percent(_), None) => false,
            (Rollout::Percent(percent), Some(scope)) => bucket(feature, scope) < percent,
        }
    }
}

/// 桶号是 `blake3(feature, 0x00, scope)` 前 8 字节小端整数对 100 取余：算法固定，跨进程、跨版本与跨平台结论相同；开关名参与哈希，同一 scope 在不同开关上落在不相关的桶里。
pub(crate) fn bucket(feature: &str, scope: &str) -> u8 {
    let mut hasher = blake3::Hasher::new();
    hasher.update(feature.as_bytes());
    hasher.update(&[0]);
    hasher.update(scope.as_bytes());
    let digest = hasher.finalize();
    let mut head = [0_u8; 8];
    head.copy_from_slice(&digest.as_bytes()[..8]);
    (u64::from_le_bytes(head) % 100) as u8
}

#[cfg(test)]
mod tests {
    use super::{bucket, FeatureRollout};

    /// 固定的输入对应固定的桶：算法一旦改变，已放量的 scope 会整体换桶，这里先失败。
    #[test]
    fn buckets_are_pinned_to_the_documented_hash() {
        let pinned: Vec<u8> = ["user:1", "user:2", "user:3", "tenant:acme", ""]
            .iter()
            .map(|scope| bucket("billing-v2", scope))
            .collect();
        assert_eq!(pinned, PINNED);
        assert_ne!(
            bucket("billing-v2", "user:1"),
            bucket("search-v3", "user:1")
        );
    }

    const PINNED: [u8; 5] = [81, 7, 57, 73, 15];

    #[test]
    fn rollouts_admit_by_bucket_and_anonymous_scopes_only_see_all() {
        let scope = "user:1";
        let at = bucket("billing-v2", scope);
        assert!(FeatureRollout::all().admits("billing-v2", None));
        assert!(!FeatureRollout::none().admits("billing-v2", Some(scope)));
        assert!(FeatureRollout::percent(at + 1).admits("billing-v2", Some(scope)));
        assert!(!FeatureRollout::percent(at).admits("billing-v2", Some(scope)));
        assert!(!FeatureRollout::percent(100).admits("billing-v2", None));
        assert!(FeatureRollout::percent(100).admits("billing-v2", Some(scope)));
        let opened = (0..1_000)
            .filter(|n| {
                FeatureRollout::percent(10).admits("billing-v2", Some(&format!("user:{n}")))
            })
            .count();
        assert!((60..=140).contains(&opened), "{opened}");
    }
}
