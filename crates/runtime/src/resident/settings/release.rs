//! release ask 期限与接管跨度的跨字段校验。接管跨度由放置常量与租约字段推出，推导见 `capabilities/resident/docs/RESIDENT.md` 第 6 节。

use super::{ResidentSettingRule, ResidentSettings, ResidentSettingsError};
use crate::resident::placement::claim::claim_span;

impl ResidentSettings {
    /// 接管方每次 release ask 的期限不超过剩余接管跨度；跨度装不下一个 `release_timeout` 时，前任的 `Busy` 永远晚于 ask 超时。
    pub(super) fn validate_release_window(&self) -> Result<(), ResidentSettingsError> {
        if self.placement_release_timeout >= claim_span(self) {
            return Err(ResidentSettingsError::new(
                "placement_release_timeout",
                ResidentSettingRule::Below("claim_span"),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn with_release_timeout(release_timeout: Duration) -> ResidentSettings {
        ResidentSettings {
            call_timeout: Duration::from_secs(10),
            placement_release_timeout: release_timeout,
            ..ResidentSettings::default()
        }
    }

    /// 默认租约下接管跨度 7.5s；`call_timeout` 放宽到 10s 后，只有接管跨度约束挡得住更长的 `release_timeout`。
    #[test]
    fn release_timeout_must_stay_below_the_claim_span_without_echoing_the_value() {
        let span = claim_span(&ResidentSettings::default());
        assert_eq!(span, Duration::from_millis(7_500));
        for release_timeout in [span, Duration::from_secs(8)] {
            let error = with_release_timeout(release_timeout)
                .validate()
                .expect_err("release_timeout covers the claim span");
            assert_eq!(
                error,
                ResidentSettingsError {
                    field: "placement_release_timeout",
                    rule: ResidentSettingRule::Below("claim_span"),
                }
            );
            assert_eq!(
                error.to_string(),
                "invalid Resident setting placement_release_timeout: must be below claim_span"
            );
        }
        assert_eq!(
            with_release_timeout(span - Duration::from_millis(1)).validate(),
            Ok(())
        );
    }
}
