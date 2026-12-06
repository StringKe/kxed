//! 功能开关展示元数据：为开关 key 绑定可读业务名称与用途说明，供管理页与列表输出使用。

/// 功能开关的展示元数据（业务名称与用途说明），全部字段均为可选。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FeatureMeta {
    pub label: Option<String>,
    pub description: Option<String>,
}

impl FeatureMeta {
    /// 同时设置业务名称与用途说明；空白字符串视为未配置。
    pub fn new(label: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            label: non_empty(label.into()),
            description: non_empty(description.into()),
        }
    }

    /// 仅设置业务名称；空白字符串视为未配置。
    pub fn label(label: impl Into<String>) -> Self {
        Self {
            label: non_empty(label.into()),
            description: None,
        }
    }

    /// 仅设置用途说明；空白字符串视为未配置。
    pub fn description(description: impl Into<String>) -> Self {
        Self {
            label: None,
            description: non_empty(description.into()),
        }
    }

    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = non_empty(label.into());
        self
    }

    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = non_empty(description.into());
        self
    }
}

fn non_empty(value: String) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else if trimmed.len() == value.len() {
        Some(value)
    } else {
        Some(trimmed.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::FeatureMeta;

    #[test]
    fn blank_metadata_values_normalize_to_none() {
        let meta = FeatureMeta::new("   ", "\t\n");
        assert_eq!(meta.label, None);
        assert_eq!(meta.description, None);

        let populated = FeatureMeta::label("  账单 2.0  ").with_description(" 启用新版账单引擎 ");
        assert_eq!(populated.label.as_deref(), Some("账单 2.0"));
        assert_eq!(populated.description.as_deref(), Some("启用新版账单引擎"));
    }
}
