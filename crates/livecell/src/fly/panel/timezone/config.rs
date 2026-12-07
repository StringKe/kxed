//! 配置驱动的业务时区切换器（`TimezoneConfig` + `TimezoneSwitcher::from_config`）。

use super::{TimezoneError, TimezoneSwitcher, ViewerTimezone};
use crate::sdui::panel::TimezoneChoice;
use serde::Deserialize;

const BUILTIN_TIMEZONES: &[&str] = &[
    "UTC",
    "Asia/Shanghai",
    "America/New_York",
    "Europe/London",
    "Asia/Tokyo",
];

/// 业务时区切换器配置：默认展示时区与置顶时区列表（支持 IANA 校验与旧别名归一化）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct TimezoneConfig {
    /// 默认业务展示时区（合法 IANA 标识或旧别名；省略时回退 `"UTC"`）。
    #[serde(default)]
    pub default_timezone: Option<String>,
    /// 置顶展示的 IANA 时区列表（支持旧别名归一化；为空时保留内置默认置顶选项）。
    #[serde(default)]
    pub pinned_timezones: Vec<String>,
}

impl TimezoneConfig {
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn default_timezone(mut self, iana: impl Into<String>) -> Self {
        self.default_timezone = Some(iana.into());
        self
    }

    #[must_use]
    pub fn pinned_timezones(
        mut self,
        timezones: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.pinned_timezones = timezones.into_iter().map(Into::into).collect();
        self
    }

    /// 是否显式配置了默认时区或置顶时区列表。
    pub fn has_explicit_config(&self) -> bool {
        self.default_timezone.is_some() || !self.pinned_timezones.is_empty()
    }
}

impl From<&TimezoneConfig> for TimezoneConfig {
    fn from(config: &TimezoneConfig) -> Self {
        config.clone()
    }
}

impl TimezoneSwitcher {
    /// 按配置构造业务时区切换器：校验并归一化默认时区与置顶时区列表（省略默认时区回退 `UTC`）。
    /// `pinned_timezones` 非空时按声明顺序去重置顶并确保默认时区可选；为空时沿用内置候选列表。
    pub fn from_config(config: impl Into<TimezoneConfig>) -> Result<Self, TimezoneError> {
        let config = config.into();
        let default_tz = match config.default_timezone.as_deref() {
            Some(raw) => ViewerTimezone::new(raw)?,
            None => ViewerTimezone::utc(),
        };

        let options = if config.pinned_timezones.is_empty() {
            let mut choices = builtin_default_choices();
            if !choices.iter().any(|opt| opt.iana() == default_tz.as_str()) {
                choices.insert(0, make_choice(default_tz.as_str()).pinned());
            }
            choices
        } else {
            let mut choices =
                Vec::with_capacity(config.pinned_timezones.len() + BUILTIN_TIMEZONES.len() + 1);
            for raw in &config.pinned_timezones {
                let tz = ViewerTimezone::new(raw)?;
                if !choices
                    .iter()
                    .any(|opt: &TimezoneChoice| opt.iana() == tz.as_str())
                {
                    choices.push(make_choice(tz.as_str()).pinned());
                }
            }
            if !choices.iter().any(|opt| opt.iana() == default_tz.as_str()) {
                choices.push(make_choice(default_tz.as_str()).pinned());
            }
            for builtin in BUILTIN_TIMEZONES {
                if !choices.iter().any(|opt| opt.iana() == *builtin) {
                    choices.push(make_choice(builtin));
                }
            }
            choices
        };

        Ok(Self::new().options(options).default_timezone(default_tz))
    }

    /// 一步从可选配置构造业务时区切换器：缺省或含非法时区时记录警告并优雅回退默认切换器（UTC + 内置置顶列表）。
    pub fn from_config_or_default<C>(config: Option<C>) -> Self
    where
        C: Into<TimezoneConfig>,
    {
        let Some(config) = config else {
            return Self::new();
        };
        match Self::from_config(config) {
            Ok(switcher) => switcher,
            Err(error) => {
                tracing::warn!(
                    target: "kxed::livecell",
                    error = %error,
                    "Invalid timezone config; falling back to default TimezoneSwitcher"
                );
                Self::new()
            }
        }
    }
}

fn builtin_default_choices() -> Vec<TimezoneChoice> {
    vec![
        make_choice("UTC").pinned(),
        make_choice("Asia/Shanghai").pinned(),
        make_choice("America/New_York"),
        make_choice("Europe/London"),
        make_choice("Asia/Tokyo"),
    ]
}

fn make_choice(iana: &str) -> TimezoneChoice {
    let label = match iana {
        "Asia/Shanghai" => "Asia/Shanghai (UTC+8)",
        other => other,
    };
    TimezoneChoice::new(iana, label)
}
