//! 动作结构化探活与诊断反馈辅助：统一展示健康态、状态码、耗时（ms）、上游错误详情与修复建议，
//! 可直接转换为页面常驻 `Alert` 或轻量通知文案，消除业务层重复拼接探活反馈字符串。

use crate::sdui::feedback::{Alert, AlertKind};
use crate::sdui::notification::{LEVEL_DANGER, LEVEL_INFO, LEVEL_SUCCESS, LEVEL_WARNING};
use crate::sdui::schema::Color;
use std::time::Duration;

/// 探活或诊断动作的健康态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticHealth {
    /// 上游连通正常、检查通过。
    Healthy,
    /// 部分能力受限、延迟偏高或存在非致命告警。
    Degraded,
    /// 连通失败、鉴权失败或上游不可用。
    Unhealthy,
    /// 未配置、已停用或尚未完成探测。
    Unknown,
}

impl DiagnosticHealth {
    /// 稳定的机器标识，可用于日志、徽章或前端数据属性。
    pub const fn token(self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::Degraded => "degraded",
            Self::Unhealthy => "unhealthy",
            Self::Unknown => "unknown",
        }
    }

    /// 映射到 `Alert` 的语义等级。
    pub const fn alert_kind(self) -> AlertKind {
        match self {
            Self::Healthy => AlertKind::Success,
            Self::Degraded => AlertKind::Warning,
            Self::Unhealthy => AlertKind::Error,
            Self::Unknown => AlertKind::Info,
        }
    }

    /// 映射到 SDUI 语义色。
    pub const fn color(self) -> Color {
        match self {
            Self::Healthy => Color::Success,
            Self::Degraded => Color::Warning,
            Self::Unhealthy => Color::Danger,
            Self::Unknown => Color::Gray,
        }
    }

    /// 映射到 `EventCtx::notify` 的通知等级字符串。
    pub const fn notification_level(self) -> &'static str {
        match self {
            Self::Healthy => LEVEL_SUCCESS,
            Self::Degraded => LEVEL_WARNING,
            Self::Unhealthy => LEVEL_DANGER,
            Self::Unknown => LEVEL_INFO,
        }
    }

    /// 默认中文健康态名称。
    pub const fn default_label(self) -> &'static str {
        match self {
            Self::Healthy => "正常",
            Self::Degraded => "降级",
            Self::Unhealthy => "异常",
            Self::Unknown => "未知",
        }
    }
}

/// 动作探活/诊断的结构化结果：承载健康态、状态码、耗时（ms）、上游错误详情、修复建议与附加明细。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionDiagnostic {
    pub health: DiagnosticHealth,
    pub title: String,
    pub status_code: Option<u16>,
    pub status_label: Option<String>,
    pub latency_ms: Option<u64>,
    pub upstream_error: Option<String>,
    pub suggestion: Option<String>,
    pub details: Vec<(String, String)>,
}

impl ActionDiagnostic {
    /// 以指定健康态与标题构造结构化诊断反馈。
    pub fn new(health: DiagnosticHealth, title: impl Into<String>) -> Self {
        Self {
            health,
            title: title.into(),
            status_code: None,
            status_label: None,
            latency_ms: None,
            upstream_error: None,
            suggestion: None,
            details: Vec::new(),
        }
    }

    /// 构造「正常」诊断反馈。
    pub fn healthy(title: impl Into<String>) -> Self {
        Self::new(DiagnosticHealth::Healthy, title)
    }

    /// 构造「降级」诊断反馈。
    pub fn degraded(title: impl Into<String>) -> Self {
        Self::new(DiagnosticHealth::Degraded, title)
    }

    /// 构造「异常」诊断反馈。
    pub fn unhealthy(title: impl Into<String>) -> Self {
        Self::new(DiagnosticHealth::Unhealthy, title)
    }

    /// 构造「未知/未探测」诊断反馈。
    pub fn unknown(title: impl Into<String>) -> Self {
        Self::new(DiagnosticHealth::Unknown, title)
    }

    /// 设置 HTTP 或上游状态码（如 `200`、`502`、`401`）。
    pub fn status_code(mut self, code: u16) -> Self {
        self.status_code = Some(code);
        self
    }

    /// 可选设置状态码。
    pub fn maybe_status_code(mut self, code: Option<u16>) -> Self {
        self.status_code = code;
        self
    }

    /// 覆盖默认状态文案（未设置时自动按健康态与状态码生成）。空白字符串会被忽略。
    pub fn status_label(mut self, label: impl Into<String>) -> Self {
        self.status_label = non_empty(label.into());
        self
    }

    /// 设置探活耗时（毫秒）。
    pub fn latency_ms(mut self, ms: u64) -> Self {
        self.latency_ms = Some(ms);
        self
    }

    /// 可选设置探活耗时（毫秒）。
    pub fn maybe_latency_ms(mut self, ms: Option<u64>) -> Self {
        self.latency_ms = ms;
        self
    }

    /// 直接以 `Duration` 记录耗时，自动换算为毫秒（上限饱和到 `u64::MAX`）。
    pub fn latency(mut self, duration: Duration) -> Self {
        let ms = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
        self.latency_ms = Some(ms);
        self
    }

    /// 设置上游错误详情；空白字符串会被忽略。
    pub fn upstream_error(mut self, error: impl Into<String>) -> Self {
        self.upstream_error = non_empty(error.into());
        self
    }

    /// 可选设置上游错误详情。
    pub fn maybe_upstream_error(mut self, error: Option<impl Into<String>>) -> Self {
        self.upstream_error = error.and_then(|value| non_empty(value.into()));
        self
    }

    /// 设置面向操作者的修复建议；空白字符串会被忽略。
    pub fn suggestion(mut self, suggestion: impl Into<String>) -> Self {
        self.suggestion = non_empty(suggestion.into());
        self
    }

    /// 可选设置修复建议。
    pub fn maybe_suggestion(mut self, suggestion: Option<impl Into<String>>) -> Self {
        self.suggestion = suggestion.and_then(|value| non_empty(value.into()));
        self
    }

    /// 追加一条结构化附加明细（如 `("能力", "建号 / 查号")`、`("出口", "sg-edge-01")`）。键或值为空时忽略。
    pub fn detail(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        if let (Some(key), Some(value)) = (non_empty(key.into()), non_empty(value.into())) {
            self.details.push((key, value));
        }
        self
    }

    /// 映射到 `EventCtx::notify` 的通知等级字符串。
    pub const fn notification_level(&self) -> &'static str {
        self.health.notification_level()
    }

    /// 生成单行关键指标摘要：健康态/状态码、耗时与附加明细。
    pub fn summary_line(&self) -> String {
        let mut parts = Vec::new();
        let status_text = match (&self.status_label, self.status_code) {
            (Some(label), Some(code)) => format!("{label}（HTTP {code}）"),
            (Some(label), None) => label.clone(),
            (None, Some(code)) => format!("{}（HTTP {code}）", self.health.default_label()),
            (None, None) => self.health.default_label().to_owned(),
        };
        parts.push(format!("状态：{status_text}"));
        if let Some(ms) = self.latency_ms {
            parts.push(format!("耗时：{ms} ms"));
        }
        for (key, value) in &self.details {
            parts.push(format!("{key}：{value}"));
        }
        parts.join(" · ")
    }

    /// 生成多行结构化说明文本，依次包含关键指标摘要、上游错误详情与修复建议。
    pub fn format_description(&self) -> String {
        let mut lines = vec![self.summary_line()];
        if let Some(error) = &self.upstream_error {
            lines.push(format!("上游错误：{error}"));
        }
        if let Some(suggestion) = &self.suggestion {
            lines.push(format!("修复建议：{suggestion}"));
        }
        lines.join("\n")
    }

    /// 转换为适合页面常驻展示的 `Alert`（默认可关闭）。
    pub fn to_alert(&self) -> Alert {
        Alert::make(self.health.alert_kind(), self.title.clone())
            .description(self.format_description())
            .closable()
    }

    /// 生成适合 `EventCtx::notify` 的紧凑单行反馈文案。
    pub fn to_notification_text(&self) -> String {
        let mut segments = vec![self.title.clone(), self.summary_line()];
        if let Some(error) = &self.upstream_error {
            segments.push(format!("上游错误：{error}"));
        }
        if let Some(suggestion) = &self.suggestion {
            segments.push(format!("修复建议：{suggestion}"));
        }
        segments.join(" | ")
    }
}

impl From<&ActionDiagnostic> for Alert {
    fn from(diagnostic: &ActionDiagnostic) -> Self {
        diagnostic.to_alert()
    }
}

impl From<ActionDiagnostic> for Alert {
    fn from(diagnostic: ActionDiagnostic) -> Self {
        diagnostic.to_alert()
    }
}

fn non_empty(value: String) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

#[cfg(test)]
mod tests;
