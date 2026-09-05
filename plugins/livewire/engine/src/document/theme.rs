use super::HeadTag;
use std::collections::BTreeMap;

/// 写在 `<html>` 上的配色属性名。CSS 用 `:root[data-kxed-theme="dark"]` 选中，
/// schema 层的 `ThemeMode::ATTRIBUTE` 必须与它逐字一致。
pub const THEME_ATTRIBUTE: &str = "data-kxed-theme";

/// 浏览器保存偏好的 localStorage key，与 `ThemeMode::STORAGE_KEY` 同值。
/// 配色是一次性 UI 偏好，不进 URL 也不进 wire 消息。
pub const THEME_STORAGE_KEY: &str = "kxed-theme";

/// 首屏防闪脚本。runtime.js 是 defer 加载的，等它跑起来第一帧已经画完，
/// 因此这段必须同步内联在 `<head>` 里，在首次绘制前把属性写好。两个 try/catch
/// 各自独立：隐私模式读 localStorage 会抛异常，抛了退化成跟随系统而不是整页挂掉。
const BOOTSTRAP: &str = r#"(function(){var r=document.documentElement,m="light";try{if(window.matchMedia("(prefers-color-scheme: dark)").matches){m="dark"}}catch(e){}try{var s=window.localStorage.getItem("kxed-theme");if(s==="light"||s==="dark"){m=s}}catch(e){}r.setAttribute("data-kxed-theme",m)})();"#;

pub(super) fn bootstrap_tag() -> HeadTag {
    HeadTag::Script {
        attributes: BTreeMap::new(),
        content: Some(BOOTSTRAP),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 脚本里是字面量，常量改名不会自动同步，靠这条把两边钉在一起。
    #[test]
    fn bootstrap_writes_the_documented_attribute_from_the_documented_storage_key() {
        assert!(BOOTSTRAP.contains(THEME_ATTRIBUTE));
        assert!(BOOTSTRAP.contains(THEME_STORAGE_KEY));
        assert!(BOOTSTRAP.contains("prefers-color-scheme: dark"));
    }

    /// localStorage 在隐私模式下会抛异常，两处访问都必须各自被 catch 兜住。
    #[test]
    fn bootstrap_guards_every_storage_and_media_access() {
        assert_eq!(BOOTSTRAP.matches("try{").count(), 2);
        assert_eq!(BOOTSTRAP.matches("catch(e){}").count(), 2);
        assert!(BOOTSTRAP.ends_with("})();"));
    }

    #[test]
    fn bootstrap_tag_is_an_inline_script_without_defer() {
        match bootstrap_tag() {
            HeadTag::Script {
                attributes,
                content,
            } => {
                assert!(attributes.is_empty());
                assert_eq!(content, Some(BOOTSTRAP));
            }
            other => panic!("theme bootstrap must be an inline script, got {other:?}"),
        }
    }
}
