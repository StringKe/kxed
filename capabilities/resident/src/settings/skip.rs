//! 跳过握手时前任最迟何时停止执行的跨字段校验。它同时依赖放置常量与超时，
//! 和其余字段的独立上下界分开，推导见 `docs/RESIDENT.md` 第 6 节。

use super::{ResidentSettingRule, ResidentSettings, ResidentSettingsError};
use crate::placement::claim::{claim_span, skip_enabled};
use crate::placement::watch::sweep_reach;

impl ResidentSettings {
    /// 跳过握手的冷激活不等前任回复：健康前任的租约不会失效，要等它的差分 sweep 走到这个 key 才撤销归属，
    /// 之后在途 `handle` 还能跑满 `call_timeout`，`deactivate` 再跑满 `deactivate_timeout`。
    /// 接管跨度盖不住这三段时，两边会同时执行同一实体。
    pub(super) fn validate_handshake_skip(&self) -> Result<(), ResidentSettingsError> {
        let predecessor_stop = sweep_reach(self)
            .saturating_add(self.call_timeout)
            .saturating_add(self.deactivate_timeout);
        if skip_enabled(self) && predecessor_stop >= claim_span(self) {
            return Err(ResidentSettingsError::new(
                "placement_claim_grace",
                ResidentSettingRule::HandshakeSkipCoverage,
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::MAX_RESIDENT_INSTANCES;
    use std::time::Duration;

    const REJECTED: Result<(), ResidentSettingsError> = Err(ResidentSettingsError {
        field: "placement_claim_grace",
        rule: ResidentSettingRule::HandshakeSkipCoverage,
    });

    /// 默认 `lease_renew_interval` 下不握手下界是 4.5s；`lease_duration + claim_grace = 5s` 打开跳过握手，接管跨度取离开保持期 7.5s。
    /// 256 个实例的 sweep 至多两次采样、每次 30ms，前任停下来还要 60ms 加两段超时。
    #[test]
    fn skipping_the_handshake_requires_the_claim_span_to_outlast_the_predecessor_stop() {
        let skipping = |call_timeout: Duration| ResidentSettings {
            capacity_instances: 256,
            placement_lease_duration: Duration::from_secs(3),
            placement_claim_grace: Duration::from_secs(2),
            call_timeout,
            deactivate_timeout: Duration::from_secs(2),
            ..ResidentSettings::default()
        };
        for call_timeout in [Duration::from_millis(5_440), Duration::from_secs(6)] {
            assert_eq!(
                skipping(call_timeout).validate(),
                REJECTED,
                "{call_timeout:?}"
            );
        }
        assert_eq!(skipping(Duration::from_millis(5_439)).validate(), Ok(()));

        // 同样的超时在窗口不到下界、一律握手时不受约束：前任回 `Released` 之前已经跑完 `deactivate`。
        let handshaking = ResidentSettings {
            placement_claim_grace: Duration::from_secs(1),
            ..skipping(Duration::from_secs(6))
        };
        assert_eq!(handshaking.validate(), Ok(()));
    }

    /// 健康前任的租约一直有效，归属要等 sweep 转到这个 key 才撤销；实例上限越大，这段越长。
    #[test]
    fn skipping_the_handshake_rejects_a_capacity_whose_sweep_outlasts_the_claim_span() {
        let skipping = |capacity_instances: usize| ResidentSettings {
            capacity_instances,
            placement_lease_duration: Duration::from_secs(3),
            placement_claim_grace: Duration::from_secs(2),
            call_timeout: Duration::from_secs(3),
            deactivate_timeout: Duration::from_secs(2),
            ..ResidentSettings::default()
        };
        assert_eq!(sweep_reach(&skipping(256)), Duration::from_millis(60));
        assert_eq!(sweep_reach(&skipping(16_384)), Duration::from_millis(1_950));
        assert_eq!(
            sweep_reach(&skipping(MAX_RESIDENT_INSTANCES)),
            Duration::from_millis(30_750)
        );
        // 两段超时合计 5s，接管跨度 7.5s 盖得住；加上 sweep 时限后 65536 起的容量盖不住。
        assert_eq!(skipping(256).validate(), Ok(()));
        assert_eq!(skipping(16_384).validate(), Ok(()));
        for capacity in [65_536, MAX_RESIDENT_INSTANCES] {
            assert_eq!(skipping(capacity).validate(), REJECTED, "{capacity}");
        }
    }

    /// 默认窗口短于不握手下界，跳过握手关闭，容量上限因此不受 sweep 时限约束。
    #[test]
    fn default_settings_keep_the_handshake_skip_disabled() {
        let defaults = ResidentSettings::default();
        assert!(!skip_enabled(&defaults));
        let widest = ResidentSettings {
            capacity_instances: MAX_RESIDENT_INSTANCES,
            ..defaults
        };
        assert!(!skip_enabled(&widest));
        assert_eq!(widest.validate(), Ok(()));
    }
}
