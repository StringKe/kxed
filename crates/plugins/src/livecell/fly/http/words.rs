//! 账户页的文案。账户页是普通 HTTP 页面，登录前没有 Viewer：语言按 `kxed_locale` cookie 与 `Accept-Language` 在 `i18n.supported` 的集合里协商；文案按 `builtin_text` 的顺序取：应用目录里这种语言的同名 key 优先，再取 Fly 内置目录。

use crate::livecell::error_response::BrandView;
use crate::livecell::fly::FlyAccounts;
use kxed_core::http::HeaderMap;
use kxed_core::http::extract::FromRequestParts;
use kxed_core::http::request::Parts;
use kxed_livecell::fly::account::{AccountError, AccountPage};
use kxed_livecell::{
    Language, Layout, Locale, MessageArg, RenderSsr, StaticDocumentOptions, Style, Text,
};
use std::convert::Infallible;
use std::sync::Arc;

/// 账户页按请求协商出的语言，连同宿主完整 `Layout`、继承后的 `Brand` 与请求时区：每个账户页外壳都由它开出。
#[derive(Clone)]
pub(super) struct Words {
    language: Language,
    layout: Option<Layout>,
    brand: Option<BrandView>,
    timezone: Option<String>,
}

impl Words {
    /// 没有注册 `LivecellPlugin` 时没有协商集合，账户页按英文显示并使用独立内联样式兜底。
    pub fn negotiate(accounts: &FlyAccounts, headers: &HeaderMap) -> Self {
        let installed = accounts.installed().ok();
        let runtime = installed
            .as_ref()
            .and_then(|installed| installed.runtime.clone());
        let language = match &runtime {
            Some(runtime) => runtime.language(crate::livecell::locale::negotiate(runtime, headers)),
            None => Language::default(),
        };
        let brand = accounts.effective_brand(None, &language);
        let timezone = requested_timezone(headers).or_else(|| {
            accounts
                .fly_config()
                .filter(|cfg| cfg.default_timezone.is_some())
                .and_then(|cfg| cfg.normalized_default_timezone().ok())
                .map(|tz| tz.as_str().to_owned())
        });
        Self {
            language,
            layout: installed.and_then(|installed| installed.layout.clone()),
            brand,
            timezone,
        }
    }

    pub fn english() -> Self {
        Self::from_language(Language::default())
    }

    pub(super) fn from_language(language: Language) -> Self {
        Self {
            language,
            layout: None,
            brand: None,
            timezone: None,
        }
    }

    #[cfg(test)]
    pub fn chinese() -> Self {
        Self {
            language: Language::from(Locale::parse("zh-CN").expect("valid zh-CN locale")),
            layout: None,
            brand: None,
            timezone: None,
        }
    }

    #[cfg(test)]
    pub fn with_timezone(mut self, tz: impl Into<String>) -> Self {
        self.timezone = Some(tz.into());
        self
    }

    pub fn timezone(&self) -> Option<&str> {
        self.timezone.as_deref()
    }

    /// 账户页外壳：标题、页面语言与继承自宿主 Panel（或显式覆写）的品牌标识。
    pub fn page(&self, title: String) -> AccountPage {
        let mut page = AccountPage::new(title)
            .lang(self.locale().to_string())
            .dir(self.locale().direction().as_str())
            .brand_title(self.t("fly-account-center-title"));
        if let Some(brand) = &self.brand {
            page = page.brand(brand.clone());
        }
        page
    }

    /// 经宿主 `Layout::static_document` 渲染 `AccountPage`（无 `LivecellPlugin` 时平滑降级为内联兜底）。
    pub fn render_account_page(&self, page: AccountPage, csrf: &str) -> String {
        let page = page
            .class("kxed-fly")
            .style(kxed_livecell::fly::ADMIN_STYLE);
        match &self.layout {
            Some(layout) => page.document_with_layout(layout, csrf),
            None => page.document(csrf),
        }
    }

    /// 携带 `RenderCtx`（含 `RenderHookRuntime` 与异步预渲染结果）经 `Layout::static_document` 渲染 `AccountPage`。
    pub fn render_account_page_with_ctx(
        &self,
        page: AccountPage,
        csrf: &str,
        ctx: &kxed_livecell::RenderCtx<'_>,
        base: &str,
    ) -> String {
        let page = page
            .class("kxed-fly")
            .style(kxed_livecell::fly::ADMIN_STYLE);
        let fallback = Layout::new();
        let (layout, inline_core) = match &self.layout {
            Some(layout) => (layout, false),
            None => (&fallback, true),
        };
        page.document_with_ctx(layout, csrf, inline_core, ctx, base)
    }

    /// 经宿主 `Layout::static_document` 渲染 Panel 外壳文档（账户中心工作区与降级 `PanelLayout`）。
    pub fn render_panel_document(
        &self,
        title: &str,
        shell: impl RenderSsr,
        include_scripts: bool,
        extra_styles: &[Style],
    ) -> String {
        let fallback = Layout::new();
        let layout = self.layout.as_ref().unwrap_or(&fallback);
        let inline_core = self.layout.is_none();
        layout.static_document(
            StaticDocumentOptions::new(title)
                .with_lang(self.locale().as_str())
                .with_dir(self.locale().direction().as_str())
                .with_body_style("margin:0")
                .with_scripts(include_scripts && !inline_core)
                .with_inline_core_styles(inline_core)
                .with_extra_styles(extra_styles),
            shell,
        )
    }

    pub fn language(&self) -> &Language {
        &self.language
    }

    pub fn locale(&self) -> &Locale {
        self.language.locale()
    }

    pub fn t(&self, key: &str) -> String {
        self.t_with(key, &[])
    }

    pub fn t_with(&self, key: &str, args: &[(&str, MessageArg)]) -> String {
        kxed_livecell::fly::i18n::builtin().text_with(&self.language, key, args)
    }

    /// 优先取 FTL 词典，返回仍等于 key 本身时按语言回退。
    pub fn t_or(&self, key: &str, zh_fallback: &str, en_fallback: &str) -> String {
        let resolved = self.t(key);
        if resolved != key {
            return resolved;
        }
        if self.locale().as_str().starts_with("zh") {
            zh_fallback.to_owned()
        } else {
            en_fallback.to_owned()
        }
    }

    /// 应用给的文案：`Text::msg` 取应用目录里这种语言的条目。
    pub fn resolve(&self, text: &Text) -> String {
        text.resolve(&self.language).into_owned()
    }

    /// 兼容应用目录与 Fly 内置目录的标签文案解析。
    pub fn resolve_label(&self, text: &Text) -> String {
        match text {
            Text::Plain(plain) => plain.to_string(),
            Text::Message(key) => self.t(key),
        }
    }

    pub fn error(&self, error: AccountError) -> String {
        self.t(error.message_key())
    }
}

impl FromRequestParts<Arc<FlyAccounts>> for Words {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        accounts: &Arc<FlyAccounts>,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self::negotiate(accounts, &parts.headers))
    }
}

fn requested_timezone(headers: &HeaderMap) -> Option<String> {
    let name = kxed_livecell::fly::panel::TIMEZONE_COOKIE;
    for value in headers.get_all(kxed_core::http::header::COOKIE) {
        let Ok(raw) = value.to_str() else {
            continue;
        };
        for pair in raw.split(';') {
            let Some((k, v)) = pair.split_once('=') else {
                continue;
            };
            if k.trim() == name {
                let candidate = percent_encoding::percent_decode_str(v.trim())
                    .decode_utf8_lossy()
                    .trim()
                    .to_owned();
                if let Ok(tz) = kxed_livecell::fly::ViewerTimezone::new(&candidate) {
                    return Some(tz.as_str().to_owned());
                }
            }
        }
    }
    None
}
