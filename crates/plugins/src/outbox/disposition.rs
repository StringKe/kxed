//! 通用 Outbox 投递终态语义：明确区分可重试失败、`Retry-After`、永久死信与不可盲目重试的 `Uncertain`。
//! `Uncertain` 表示请求已离开本机且对端状态未知（如资金、短信、无幂等键第三方回调超时），严禁触发自动重试，直接移入死信等待人工对账。

use std::time::Duration;

/// 通用 Outbox 单次投递处置结论。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeliveryDisposition {
    /// 已明确送达。
    Delivered,
    /// 明确未生效或可安全重发，按默认退避重试。
    Retry { reason: String },
    /// 上游要求按指定时长限流等待后重试。
    RetryAfter { delay: Duration, reason: String },
    /// 请求已发出但结局不明（如非幂等超时、断连无回执）；严禁自动重试，直接转人工核对死信。
    Uncertain { reason: String },
    /// 永久失败（被明确拒绝、权限吊销或载荷非法）；不重试，直接转死信。
    DeadLetter { reason: String },
}

impl DeliveryDisposition {
    pub fn delivered() -> Self {
        Self::Delivered
    }

    pub fn retry(reason: impl Into<String>) -> Self {
        Self::Retry {
            reason: reason.into(),
        }
    }

    pub fn retry_after(delay: Duration, reason: impl Into<String>) -> Self {
        Self::RetryAfter {
            delay,
            reason: reason.into(),
        }
    }

    /// 构造不可盲目重试的 `Uncertain` 终态，强制直接进入人工核对死信。
    pub fn uncertain(reason: impl Into<String>) -> Self {
        Self::Uncertain {
            reason: reason.into(),
        }
    }

    pub fn dead_letter(reason: impl Into<String>) -> Self {
        Self::DeadLetter {
            reason: reason.into(),
        }
    }

    /// 是否允许由 Outbox 自动重发；`Uncertain` 与 `DeadLetter` 恒为 `false`。
    pub fn should_retry(&self) -> bool {
        matches!(self, Self::Retry { .. } | Self::RetryAfter { .. })
    }

    /// 是否应立即移入死信表；`Uncertain` 与 `DeadLetter` 恒为 `true`。
    pub fn is_dead_letter(&self) -> bool {
        matches!(self, Self::Uncertain { .. } | Self::DeadLetter { .. })
    }

    /// 是否属于不可自动重发的 `Uncertain` 终态。
    pub fn is_uncertain(&self) -> bool {
        matches!(self, Self::Uncertain { .. })
    }

    /// 返回写入死信表的诊断原因；`Uncertain` 统一附加 `[uncertain]` 标记便于人工对账筛选。
    pub fn dead_letter_reason(&self) -> Option<String> {
        match self {
            Self::Uncertain { reason } => Some(format_uncertain_reason(reason)),
            Self::DeadLetter { reason } => Some(reason.clone()),
            _ => None,
        }
    }
}

/// 为 `Uncertain` 死信原因统一添加 `[uncertain]` 前缀（避免重复叠加）。
pub fn format_uncertain_reason(reason: &str) -> String {
    let trimmed = reason.trim();
    if trimmed.starts_with("[uncertain]") {
        trimmed.to_owned()
    } else if trimmed.is_empty() {
        "[uncertain] delivery outcome unknown (do not auto-retry)".to_owned()
    } else {
        format!("[uncertain] {trimmed}")
    }
}

#[cfg(test)]
mod tests {
    use super::{DeliveryDisposition, format_uncertain_reason};
    use std::time::Duration;

    #[test]
    fn uncertain_never_retries_and_routes_directly_to_dead_letter() {
        let uncertain = DeliveryDisposition::uncertain("upstream read timed out");
        assert!(!uncertain.should_retry());
        assert!(uncertain.is_dead_letter());
        assert!(uncertain.is_uncertain());
        assert_eq!(
            uncertain.dead_letter_reason().as_deref(),
            Some("[uncertain] upstream read timed out")
        );
        assert_eq!(
            format_uncertain_reason("[uncertain] already tagged"),
            "[uncertain] already tagged"
        );
    }

    #[test]
    fn retry_and_dead_letter_classifications_match_contract() {
        assert!(DeliveryDisposition::retry("503").should_retry());
        assert!(DeliveryDisposition::retry_after(Duration::from_secs(5), "429").should_retry());
        assert!(!DeliveryDisposition::delivered().should_retry());
        assert!(!DeliveryDisposition::dead_letter("400").should_retry());
        assert!(DeliveryDisposition::dead_letter("400").is_dead_letter());
    }
}
