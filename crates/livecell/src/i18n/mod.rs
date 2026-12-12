//! 界面文案的语言目录与协商。目录、`Locale`、协商与回退规则来自 `kxed-i18n`，与普通 HTTP 的 i18n plugin 是同一份实现；
//! locale 在 mount 时协商一次并随 page 保存，render 经 `RenderCtx::t` 同步取文案，宿主负责从请求里取协商输入。

#[cfg(test)]
mod tests;

pub use kxed_i18n::{
    check_setup, cookie_locale, cookie_locale_named, locale_set_cookie, locale_set_cookie_named,
    negotiate, Catalog, CatalogBuilder, DateLength, I18n, I18nError, Language, Locale,
    LocaleInputs, MessageArg, PageLanguage, LOCALE_COOKIE, LOCALE_COOKIE_MAX_AGE,
    MAX_ACCEPT_LANGUAGE_BYTES, MAX_LOCALE_BYTES,
};

pub(crate) use kxed_i18n::I18n as I18nSetup;

use std::borrow::Cow;
use std::sync::OnceLock;

/// browser runtime 自建提示与默认通知渲染器关闭键的内置文案。
pub(crate) const BUILTIN_SOURCES: &[(&str, &str)] = &[
    ("en", include_str!("en.ftl")),
    ("hi", include_str!("hi.ftl")),
    ("zh-CN", include_str!("zh-CN.ftl")),
];

/// 默认通知渲染器关闭键的 key，与 SDUI 的 `sdui-notification-close` 同一词序。
pub(crate) const NOTIFICATION_CLOSE_KEY: &str = "livecell-notification-close";

/// 内置目录覆盖 en、hi 与 zh-CN，其他语言回到英文。
pub(crate) fn builtin() -> &'static Catalog {
    static BUILTIN: OnceLock<Catalog> = OnceLock::new();
    BUILTIN.get_or_init(|| {
        Catalog::builder()
            .add_sources(BUILTIN_SOURCES)
            .expect("Livecell built-in catalogs parse")
            .build()
    })
}

/// 组件库内置文案的唯一查找顺序：应用目录里 page locale 这一种语言的同名 key，再取内置目录（page locale 不在其中时回到英文）。
/// 应用目录不沿回退链走，否则应用的英文条目会遮住内置的中文。
pub fn builtin_text(
    page: &impl PageLanguage,
    builtin: &Catalog,
    key: &str,
    args: &[(&str, MessageArg)],
) -> String {
    let locale = page.locale();
    page.catalog()
        .and_then(|catalog| catalog.get_exact(locale, key, args))
        .unwrap_or_else(|| builtin.message_with(locale, key, args))
}

/// 应用自己的文案：只查应用目录，沿 `Catalog::message_with` 的回退链（page locale、默认语言、`en`），没有目录或查不到时返回 key。
/// `ctx.t`、`ClosureCtx::t` 与 `Text::resolve` 都按它取；组件库内置 key 用 `builtin_text`。
pub fn app_text(page: &impl PageLanguage, key: &str, args: &[(&str, MessageArg)]) -> String {
    match page.catalog() {
        Some(catalog) => catalog.message_with(page.locale(), key, args),
        None => key.to_string(),
    }
}

/// 没有装语言设置的 page 使用的 locale。
pub(crate) fn fallback() -> &'static Locale {
    static EN: OnceLock<Locale> = OnceLock::new();
    EN.get_or_init(Locale::en)
}

/// 组件声明期就要给出、渲染期才知道语言的文案：`Text::msg` 存目录 key，由 render 时的 locale 解析；普通字符串原样输出。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Text {
    Plain(Cow<'static, str>),
    Message(Cow<'static, str>),
}

impl Text {
    pub fn plain(text: impl Into<Cow<'static, str>>) -> Self {
        Self::Plain(text.into())
    }

    /// 原样显示的字面文案；`plain` 收 `impl Into` 不能是 `const fn`，`const` 声明（如 `MemberRoleOptions::OPTIONS`）里写这个。
    pub const fn literal(text: &'static str) -> Self {
        Self::Plain(Cow::Borrowed(text))
    }

    /// 目录 key 是代码里的字面量，所以 `const` 声明（如 `MemberRoleOptions::OPTIONS`）里也能写；运行期拼出的 key 写 `Text::Message(key.into())`。
    pub const fn msg(key: &'static str) -> Self {
        Self::Message(Cow::Borrowed(key))
    }

    /// `Text::msg` 按 `app_text` 只取应用目录，查不到时是 key 本身；SDUI 内置 key 经 `ClosureCtx::text` 取。
    pub fn resolve(&self, page: &impl PageLanguage) -> Cow<'_, str> {
        match self {
            Self::Plain(text) => Cow::Borrowed(text),
            Self::Message(key) => Cow::Owned(app_text(page, key, &[])),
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
