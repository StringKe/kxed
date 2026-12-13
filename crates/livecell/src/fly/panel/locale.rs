//! 顶栏语言切换器配置：在 Panel 顶栏提供简洁的语言下拉菜单，点击切换后经 Livecell 写入 `<slug>_locale` Cookie 并刷新页面上下文。

use super::hook_runtime::RenderedFragment;
use crate::fly::i18n;
use crate::i18n::LOCALE_COOKIE;
use crate::sdui::panel::{LocaleChoice, LocaleSwitch};
use crate::sdui::{MessageArg, RenderCtx, SchemaNode, SchemaRender};

/// Panel 顶栏语言切换器配置。
#[derive(Clone, Debug)]
pub struct LocaleSwitcher {
    options: Vec<LocaleChoice>,
    cookie_name: String,
}

impl Default for LocaleSwitcher {
    fn default() -> Self {
        Self::new()
    }
}

impl LocaleSwitcher {
    /// 默认包含简体中文（`zh-CN`）与英文（`en`），可通过 `.options(...)` 或 `.option(...)` 覆盖或扩展。
    pub fn new() -> Self {
        Self {
            options: vec![
                LocaleChoice::new("zh-CN", "简体中文").short_label("中文"),
                LocaleChoice::new("en", "English").short_label("EN"),
            ],
            cookie_name: LOCALE_COOKIE.to_owned(),
        }
    }

    /// 替换全部候选项。
    pub fn options(mut self, options: impl IntoIterator<Item = LocaleChoice>) -> Self {
        self.options = options.into_iter().collect();
        self
    }

    /// 追加单个语言选项（自动推导短标签）。
    pub fn option(mut self, tag: impl Into<String>, label: impl Into<String>) -> Self {
        self.options.push(LocaleChoice::new(tag, label));
        self
    }

    /// 追加单个语言选项并显式指定顶栏短标签（如 `中文`、`EN`）。
    pub fn option_short(
        mut self,
        tag: impl Into<String>,
        label: impl Into<String>,
        short: impl Into<String>,
    ) -> Self {
        self.options
            .push(LocaleChoice::new(tag, label).short_label(short));
        self
    }

    /// 按应用 `slug` 派生静态兜底 Cookie 名（`<slug>_locale`）；Livecell 页面默认已由服务端 `/locale` 端点写入同名前缀 Cookie。
    pub fn app_slug(mut self, slug: impl AsRef<str>) -> Self {
        let slug = slug.as_ref().trim();
        if !slug.is_empty() {
            self.cookie_name = format!("{slug}_locale");
        }
        self
    }

    /// 显式指定静态兜底 Cookie 名（默认 `kxed_locale`）。
    pub fn cookie_name(mut self, name: impl Into<String>) -> Self {
        let name = name.into();
        if !name.trim().is_empty() {
            self.cookie_name = name;
        }
        self
    }

    pub fn current_options(&self) -> &[LocaleChoice] {
        &self.options
    }

    pub fn current_cookie_name(&self) -> &str {
        &self.cookie_name
    }

    pub(in crate::fly::panel) fn render(&self, ctx: &RenderCtx<'_>) -> Option<SchemaNode> {
        if self.options.is_empty() {
            return None;
        }
        let current = ctx.locale().as_str();
        let display = self
            .options
            .iter()
            .find(|opt| opt.tag().eq_ignore_ascii_case(current))
            .map_or(current, LocaleChoice::label);
        let aria = i18n::text(
            ctx,
            "fly-locale-switch-current",
            &[("locale", MessageArg::from(display))],
        );
        let switch = LocaleSwitch::make(current, self.options.clone())
            .cookie_name(&self.cookie_name)
            .aria_label(aria);
        Some(RenderedFragment::capture(|sink| sink.render(ctx.render(switch))).into_node())
    }
}

impl crate::fly::panel::Panel {
    /// 在 Panel 顶栏挂载语言切换下拉按钮，点击切换并写入对齐 `<slug>_locale` 的持久化 Cookie 后刷新页面上下文。
    pub fn locale_switcher(mut self, switcher: LocaleSwitcher) -> Self {
        self.shared.locale_switcher = Some(switcher);
        self
    }
}
