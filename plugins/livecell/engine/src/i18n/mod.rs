//! 界面文案的语言目录与协商。目录、`Locale`、协商与回退规则来自 `kxed-i18n`，与普通 HTTP 的 i18n plugin 是同一份实现；
//! locale 在 mount 时协商一次并随 page 保存，render 经 `RenderCtx::t` 同步取文案，宿主负责从请求里取协商输入。

#[cfg(test)]
mod tests;

pub use kxed_i18n::{
    check_setup, cookie_locale, locale_set_cookie, negotiate, Catalog, CatalogBuilder, I18nError,
    Locale, LocaleInputs, MessageArg, LOCALE_COOKIE, LOCALE_COOKIE_MAX_AGE,
    MAX_ACCEPT_LANGUAGE_BYTES, MAX_LOCALE_BYTES,
};

pub(crate) use kxed_i18n::I18n as I18nSetup;

use std::borrow::Cow;
use std::sync::OnceLock;

/// browser runtime 自建提示与默认通知渲染器关闭键的内置文案。
pub(crate) const BUILTIN_SOURCES: &[(&str, &str)] = &[
    ("en", include_str!("en.ftl")),
    ("zh-CN", include_str!("zh-CN.ftl")),
];

/// 默认通知渲染器关闭键的 key，与 SDUI 的 `sdui-notification-close` 同一词序。
pub(crate) const NOTIFICATION_CLOSE_KEY: &str = "livecell-notification-close";

/// 内置目录只覆盖 en 与 zh-CN，其他语言回到英文。
pub(crate) fn builtin() -> &'static Catalog {
    static BUILTIN: OnceLock<Catalog> = OnceLock::new();
    BUILTIN.get_or_init(|| {
        Catalog::builder()
            .add_sources(BUILTIN_SOURCES)
            .expect("Livecell built-in catalogs parse")
            .build()
    })
}

/// 组件库内置文案的唯一查找顺序：应用目录里 page locale 这一种语言的同名 key，再取内置目录
/// （page locale 不在其中时回到英文）。应用目录不沿回退链走，否则应用的英文条目会遮住内置的中文。
pub fn builtin_text(
    app: Option<&Catalog>,
    builtin: &Catalog,
    locale: &Locale,
    key: &str,
    args: &[(&str, MessageArg)],
) -> String {
    app.and_then(|catalog| catalog.get_exact(locale, key, args))
        .unwrap_or_else(|| builtin.message_with(locale, key, args))
}

/// 没有装语言设置的 page 使用的 locale。
pub(crate) fn fallback() -> &'static Locale {
    static EN: OnceLock<Locale> = OnceLock::new();
    EN.get_or_init(Locale::en)
}

/// 组件声明期就要给出、渲染期才知道语言的文案：`Text::msg` 存目录 key，
/// 由 render 时的 locale 解析；普通字符串原样输出。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Text {
    Plain(Cow<'static, str>),
    Message(Cow<'static, str>),
}

impl Text {
    pub fn plain(text: impl Into<Cow<'static, str>>) -> Self {
        Self::Plain(text.into())
    }

    pub fn msg(key: impl Into<Cow<'static, str>>) -> Self {
        Self::Message(key.into())
    }

    pub fn resolve(&self, ctx: &crate::RenderCtx<'_>) -> Cow<'_, str> {
        match self {
            Self::Plain(text) => Cow::Borrowed(text),
            Self::Message(key) => Cow::Owned(ctx.t(key)),
        }
    }

    pub fn resolve_in(&self, catalog: Option<&Catalog>, locale: &Locale) -> Cow<'_, str> {
        match (self, catalog) {
            (Self::Plain(text), _) => Cow::Borrowed(text),
            (Self::Message(key), Some(catalog)) => Cow::Owned(catalog.message(locale, key)),
            (Self::Message(key), None) => Cow::Borrowed(key),
        }
    }
}

impl From<&'static str> for Text {
    fn from(text: &'static str) -> Self {
        Self::plain(text)
    }
}

impl From<String> for Text {
    fn from(text: String) -> Self {
        Self::plain(text)
    }
}
