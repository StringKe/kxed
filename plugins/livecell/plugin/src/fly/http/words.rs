//! 账户页的文案。账户页是普通 HTTP 页面，登录前没有 Viewer：语言按 `kxed_locale` cookie 与 `Accept-Language`
//! 在 `livecell.i18n.*` 的集合里协商；文案按 `builtin_text` 的顺序取：应用目录里这种语言的同名 key 优先，再取 Fly 内置目录。

use crate::fly::FlyAccounts;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::HeaderMap;
use kxed_livecell::{LivecellRuntime, Locale, MessageArg, RenderCtx};
use kxed_livecell_fly::account::AccountError;
use std::convert::Infallible;
use std::sync::Arc;

#[derive(Clone)]
pub(super) struct Words {
    locale: Locale,
    runtime: Option<Arc<LivecellRuntime>>,
}

impl Words {
    /// 没有注册 `LivecellPlugin` 时没有协商集合，账户页按英文显示。
    pub fn negotiate(accounts: &FlyAccounts, headers: &HeaderMap) -> Self {
        let runtime = accounts
            .installed()
            .ok()
            .and_then(|installed| installed.runtime.clone());
        let locale = match &runtime {
            Some(runtime) => crate::locale::negotiate(runtime, headers),
            None => Locale::en(),
        };
        Self { locale, runtime }
    }

    pub fn english() -> Self {
        Self {
            locale: Locale::en(),
            runtime: None,
        }
    }

    pub fn locale(&self) -> &Locale {
        &self.locale
    }

    pub fn t(&self, key: &str) -> String {
        self.t_with(key, &[])
    }

    pub fn t_with(&self, key: &str, args: &[(&str, MessageArg)]) -> String {
        let catalog = self.runtime.as_deref().and_then(LivecellRuntime::catalog);
        let page = RenderCtx::new("", 0).with_locale(&self.locale, catalog);
        kxed_livecell_fly::i18n::builtin().text_with(&page, key, args)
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
