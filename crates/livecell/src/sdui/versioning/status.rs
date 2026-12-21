//! 语义版本状态枚举：SDUI 展示组件与 Fly 资源版本管理契约共用同一定义，确保颜色、徽章与三语翻译一致。

use crate::sdui::i18n::builtin;
use crate::sdui::{Badge, BadgeVariant, Color, PageLanguage};
use serde::{Deserialize, Serialize};

/// 版本的生命周期语义状态。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionStatus {
    Current,
    #[default]
    Published,
    Draft,
    Scheduled,
    RolledBack,
    Archived,
}

impl VersionStatus {
    /// 稳定的短标识，写入 DOM `data-version-status` 属性与序列化通道。
    pub const fn token(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Published => "published",
            Self::Draft => "draft",
            Self::Scheduled => "scheduled",
            Self::RolledBack => "rolled_back",
            Self::Archived => "archived",
        }
    }

    /// 语义状态色，统一复用 `Color` token。
    pub const fn color(self) -> Color {
        match self {
            Self::Current => Color::Primary,
            Self::Published => Color::Success,
            Self::Draft => Color::Gray,
            Self::Scheduled => Color::Info,
            Self::RolledBack => Color::Warning,
            Self::Archived => Color::Gray,
        }
    }

    /// 内置三语 FTL 文案键。
    pub const fn i18n_key(self) -> &'static str {
        match self {
            Self::Current => "sdui-versioning-status-current",
            Self::Published => "sdui-versioning-status-published",
            Self::Draft => "sdui-versioning-status-draft",
            Self::Scheduled => "sdui-versioning-status-scheduled",
            Self::RolledBack => "sdui-versioning-status-rolled-back",
            Self::Archived => "sdui-versioning-status-archived",
        }
    }

    /// 按页面语言解析本地化状态名称。
    pub fn localized_label(self, page: &impl PageLanguage) -> String {
        builtin().text(page, self.i18n_key())
    }

    /// 生成语义状态徽章。
    pub fn badge(self, page: &impl PageLanguage) -> Badge {
        let variant = match self {
            Self::Current => BadgeVariant::Filled,
            Self::Archived => BadgeVariant::Outline,
            _ => BadgeVariant::Light,
        };
        Badge::make(self.localized_label(page))
            .color(self.color())
            .variant(variant)
    }

    pub const fn is_current(self) -> bool {
        matches!(self, Self::Current)
    }
}
