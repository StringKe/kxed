/// 写在 `<html>` 上的配色属性名。CSS 用 `:root[data-kxed-theme="dark"]` 选中，schema 层的 `ThemeMode::ATTRIBUTE` 必须与它逐字一致。
pub const THEME_ATTRIBUTE: &str = "data-kxed-theme";

/// 浏览器保存偏好的 localStorage key，与 `ThemeMode::STORAGE_KEY` 同值。
/// 配色是一次性 UI 偏好，不进 URL 也不进 wire 消息。
pub const THEME_STORAGE_KEY: &str = "kxed-theme";

#[cfg(test)]
mod tests {
    use super::*;

    /// 首屏主题脚本里是字面量，常量改名不会自动同步，靠这条把两边钉在一起。
    #[test]
    fn theme_script_writes_the_documented_attribute_from_the_documented_storage_key() {
        let script = include_str!("../../assets/theme.js");
        assert!(script.contains(&format!("'{THEME_ATTRIBUTE}'")));
        assert!(script.contains(&format!("'{THEME_STORAGE_KEY}'")));
        assert!(script.contains("prefers-color-scheme: dark"));
        assert!(script.contains("data-kxed-submit-guard"));
        assert!(script.contains("data-kxed-submitting"));
        assert!(script.contains("pageshow"));
    }
}
