/// `field` 与规则里引用的名字都是 `TaskSettings` 字段名；宿主可以据此映射回自己的配置键。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid Task setting {field}: {rule}")]
pub struct TaskSettingsError {
    pub field: &'static str,
    pub rule: TaskSettingRule,
}

impl TaskSettingsError {
    pub(super) fn bound(field: &'static str, requirement: &'static str) -> Self {
        Self {
            field,
            rule: TaskSettingRule::Bound(requirement),
        }
    }

    pub(super) fn related(field: &'static str, rule: TaskSettingRule) -> Self {
        Self { field, rule }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskSettingRule {
    /// 字段自身的取值范围，内容是可直接展示的要求。
    Bound(&'static str),
    NotAbove(&'static str),
    NotBelow(&'static str),
    NotAboveThirdOf(&'static str),
}

impl std::fmt::Display for TaskSettingRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bound(requirement) => f.write_str(requirement),
            Self::NotAbove(other) => write!(f, "must not exceed {other}"),
            Self::NotBelow(other) => write!(f, "must be at least {other}"),
            Self::NotAboveThirdOf(other) => write!(f, "must not exceed one third of {other}"),
        }
    }
}
