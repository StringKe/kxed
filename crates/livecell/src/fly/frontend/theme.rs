use super::assets::FrontendFile;
use crate::page::PanelTheme;
use std::borrow::Cow;

const BASE_CSS: &str = concat!(
    include_str!("../../../assets/tokens.css"),
    include_str!("../../../assets/tokens-components.css"),
    include_str!("../../../assets/color.css"),
);
const THEME_JS: &str = include_str!("../../../assets/frontend-theme.js");

/// 前端页面可引用的后台主题：`__theme.css` 是后台的 `--kxed-*` 变量加 `Panel::theme` 的覆写，`__theme.js` 跟随后台深浅色。
pub(crate) struct FrontendTheme {
    overrides: Option<String>,
}

impl FrontendTheme {
    pub(crate) fn new(theme: Option<&PanelTheme>) -> Self {
        Self {
            overrides: theme.and_then(PanelTheme::to_css),
        }
    }

    pub(super) fn file(&self, path: &str) -> Option<FrontendFile> {
        match path.trim_start_matches('/') {
            "__theme.css" => {
                let css = match &self.overrides {
                    Some(overrides) => Cow::Owned(format!("{BASE_CSS}{overrides}\n").into_bytes()),
                    None => Cow::Borrowed(BASE_CSS.as_bytes()),
                };
                Some(FrontendFile::new(css, "__theme.css"))
            }
            "__theme.js" => Some(FrontendFile::new(
                Cow::Borrowed(THEME_JS.as_bytes()),
                "__theme.js",
            )),
            _ => None,
        }
    }
}
