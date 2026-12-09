//! 账户页的文案。账户页是普通 HTTP 页面，登录前没有 Viewer：语言按 `kxed_locale` cookie 与 `Accept-Language` 在 `i18n.supported` 的集合里协商；文案按 `builtin_text` 的顺序取：应用目录里这种语言的同名 key 优先，再取 Fly 内置目录。

use crate::livecell::fly::FlyAccounts;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::HeaderMap;
use kxed_livecell::fly::account::{AccountError, AccountPage};
use kxed_livecell::{HeadTag, Html, Language, Locale, MessageArg, Text};
use std::convert::Infallible;
use std::sync::Arc;

/// 账户页按请求协商出的语言，连同 Livecell 的配色脚本：每个账户页外壳都由它开出。
#[derive(Clone)]
pub(super) struct Words {
    language: Language,
    theme: Option<HeadTag>,
    brand: Option<Html>,
}

impl Words {
    /// 没有注册 `LivecellPlugin` 时没有协商集合，账户页按英文显示。
    pub fn negotiate(accounts: &FlyAccounts, headers: &HeaderMap) -> Self {
        let installed = accounts.installed().ok();
        let runtime = installed
            .as_ref()
            .and_then(|installed| installed.runtime.clone());
        let language = match &runtime {
            Some(runtime) => runtime.language(crate::livecell::locale::negotiate(runtime, headers)),
            None => Language::default(),
        };
        Self {
            language,
            theme: installed.and_then(|installed| installed.theme.clone()),
            brand: accounts.account_brand().cloned(),
        }
    }

    pub fn english() -> Self {
        Self {
            language: Language::default(),
            theme: None,
            brand: None,
        }
    }

    /// 账户页外壳：标题、页面语言、品牌标识与配色脚本。
    pub fn page(&self, title: String) -> AccountPage {
        let mut page = AccountPage::new(title)
            .lang(self.locale().to_string())
            .brand_title(self.t("fly-account-center-title"));
        if let Some(brand) = &self.brand {
            page = page.brand(brand.clone());
        }
        match &self.theme {
            Some(theme) => page.head(theme.clone()),
            None => page,
        }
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

    /// 应用给的文案：`Text::msg` 取应用目录里这种语言的条目。
    pub fn resolve(&self, text: &Text) -> String {
        text.resolve(&self.language).into_owned()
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
