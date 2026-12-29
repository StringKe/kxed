/// 写在 `<html>` 上的配色属性名。CSS 用 `:root[data-kxed-theme="dark"]` 选中，schema 层的 `ThemeMode::ATTRIBUTE` 必须与它逐字一致。
pub const THEME_ATTRIBUTE: &str = "data-kxed-theme";

/// 浏览器保存偏好的 localStorage key，与 `ThemeMode::STORAGE_KEY` 同值。
/// 配色是一次性 UI 偏好，不进 URL 也不进 wire 消息。
pub const THEME_STORAGE_KEY: &str = "kxed-theme";

/// 声明默认配色的属性名，写在 `<html>` 或主题脚本标签上，取值只有 `light` 与 `dark`；没有保存过选择时首屏脚本与 runtime 按它取值。
pub(crate) const DEFAULT_THEME_ATTRIBUTE: &str = "data-kxed-default-theme";
