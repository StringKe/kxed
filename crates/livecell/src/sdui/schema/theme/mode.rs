//! 深色模式控制面。配色由 `color-scheme` 加 `light-dark()` 决定，`<html>` 上的 `data-kxed-theme` 覆盖 `color-scheme`，因此切换主题不重排 DOM，也不需要为每个组件写第二套 class。

/// 页面配色偏好。`System` 跟随操作系统，另外两档强制覆盖。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    /// 写在 `<html>` 上的属性名，CSS 用 `:root[data-kxed-theme="dark"]` 选中。
    pub const ATTRIBUTE: &'static str = "data-kxed-theme";

    /// 浏览器保存偏好的 localStorage key。配色是一次性 UI 偏好，不影响服务端渲染结果，因此不进 URL 也不进 wire 消息。
    pub const STORAGE_KEY: &'static str = "kxed-theme";

    pub const fn value(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// 解析持久化值。未知取值退回 `System`：偏好读坏不该让页面失去配色。
    pub fn parse(value: &str) -> Self {
        match value {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::System,
        }
    }
}

/// engine 不依赖 sdui，两层各存一份属性名与 storage key 的字面量。只有这里能钉住它们一致，不一致会让首屏内联脚本与 runtime 写出两个不同的属性。
#[cfg(test)]
mod tests {
    use super::ThemeMode;

    #[test]
    fn theme_attribute_and_storage_key_match_the_runtime_layer() {
        assert_eq!(ThemeMode::ATTRIBUTE, crate::THEME_ATTRIBUTE);
        assert_eq!(ThemeMode::STORAGE_KEY, crate::THEME_STORAGE_KEY);
        // 浏览器脚本与 theme.browser.test.mjs 里写的是同一个字面量。
        assert_eq!(crate::THEME_STORAGE_KEY, "kxed-theme");
    }
}
