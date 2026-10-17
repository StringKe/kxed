//! 组件库自带的界面文案。SDUI 与上层应用库各带一份内置目录，按页面 locale 取文案；
//! 应用装进 runtime 的目录里同一语言的同名 key 优先，其次是内置目录，最后回到英文。

#[cfg(test)]
mod tests;

pub use kxed_livecell::i18n::*;

use crate::RenderCtx;
use std::collections::HashSet;
use std::sync::OnceLock;

pub const EN_FTL: &str = include_str!("en.ftl");
pub const ZH_CN_FTL: &str = include_str!("zh-CN.ftl");

/// SDUI 内置目录覆盖的语言与 FTL 源。
pub const SOURCES: &[(&str, &str)] = &[("en", EN_FTL), ("zh-CN", ZH_CN_FTL)];

/// 随代码编译进来的一份目录与它定义的 key 集合：组件库的内置文案，或应用的全部界面文案。
/// 应用声明一行 `static MESSAGES: LazyLock<Builtin>`，交给 `LivecellPlugin::with_messages` 后 `ctx.t` 也取得到。
pub struct Builtin {
    catalog: Catalog,
    keys: HashSet<String>,
    sources: Vec<(String, String)>,
}

impl Builtin {
    pub fn new(sources: &[(&str, &str)]) -> Result<Self, I18nError> {
        let mut builder = Catalog::builder();
        let mut keys = HashSet::new();
        for (locale, source) in sources {
            builder = builder.add_ftl(locale, *source)?;
            keys.extend(message_keys(source));
        }
        Ok(Self {
            catalog: builder.build(),
            keys,
            sources: sources
                .iter()
                .map(|(locale, source)| (locale.to_string(), source.to_string()))
                .collect(),
        })
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// 构造时交入的 `(locale, FTL)` 源表，供 runtime 目录装入同一份文案。
    pub fn sources(&self) -> Vec<(&str, &str)> {
        self.sources
            .iter()
            .map(|(locale, source)| (locale.as_str(), source.as_str()))
            .collect()
    }

    pub fn defines(&self, key: &str) -> bool {
        self.keys.contains(key)
    }

    /// 本目录的 key 按 `builtin_text` 的顺序取：页面目录里 page locale 这一种语言的条目，
    /// 再取本目录（不覆盖这种语言时回到英文）。其他 key 交给页面目录。
    pub fn resolve(&self, page: &RenderCtx<'_>, key: &str, args: &[(&str, MessageArg)]) -> String {
        if !self.defines(key) {
            return page.t_with(key, args);
        }
        builtin_text(page.catalog(), &self.catalog, page.locale(), key, args)
    }

    /// render 之外按已知 locale 取文案：没有页面目录，只取本目录，不覆盖这种语言时回到英文。
    pub fn text(&self, locale: &Locale, key: &str) -> String {
        self.text_with(locale, key, &[])
    }

    pub fn text_with(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> String {
        self.text_in(None, locale, key, args)
    }

    /// render 之外按 mount 时记下的应用目录（`MountCtx::catalog`）与 locale 取文案，顺序与 [`Self::resolve`] 相同。
    pub fn text_in(
        &self,
        catalog: Option<&Catalog>,
        locale: &Locale,
        key: &str,
        args: &[(&str, MessageArg)],
    ) -> String {
        self.resolve(
            &RenderCtx::new("", 0).with_locale(locale, catalog),
            key,
            args,
        )
    }

    /// 带到 render 再按 page locale 解析的一条文案，用于 `ResourceError` 与 `RecordError`。
    pub const fn message(&'static self, key: &'static str) -> BuiltinMessage {
        BuiltinMessage::new(self, key)
    }

    /// 组件标签：render 时按 page locale 解析。
    pub fn label(&'static self, key: &'static str) -> crate::Closure<String> {
        self.label_with(key, Vec::new())
    }

    pub fn label_with(
        &'static self,
        key: &'static str,
        args: Vec<(&'static str, MessageArg)>,
    ) -> crate::Closure<String> {
        crate::Closure::new(move |ctx| ctx.builtin(self, key, &args))
    }
}

/// 指向某份 `Builtin` 目录的一条文案。错误在取数时还不知道 page locale，带着它到 render 再解析。
#[derive(Clone, Copy)]
pub struct BuiltinMessage {
    builtin: &'static Builtin,
    key: &'static str,
}

impl BuiltinMessage {
    pub const fn new(builtin: &'static Builtin, key: &'static str) -> Self {
        Self { builtin, key }
    }

    pub const fn key(&self) -> &'static str {
        self.key
    }

    pub fn is_defined_by(&self, builtin: &Builtin) -> bool {
        std::ptr::eq(self.builtin, builtin)
    }

    pub fn resolve(&self, ctx: &crate::ClosureCtx<'_>) -> String {
        ctx.builtin(self.builtin, self.key, &[])
    }

    /// render 之外按已知 locale 取文案：目录不覆盖这种语言时回到英文。
    pub fn text(&self, locale: &Locale) -> String {
        self.builtin.text(locale, self.key)
    }

    /// 与 [`Builtin::text_in`] 相同，应用目录里的同名条目优先。
    pub fn text_in(&self, catalog: Option<&Catalog>, locale: &Locale) -> String {
        self.builtin.text_in(catalog, locale, self.key, &[])
    }
}

impl PartialEq for BuiltinMessage {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.builtin, other.builtin) && self.key == other.key
    }
}

impl Eq for BuiltinMessage {}

impl std::fmt::Debug for BuiltinMessage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("BuiltinMessage")
            .field(&self.key)
            .finish()
    }
}

/// FTL 源里定义的 message id，按出现顺序。term 与注释不算。
pub fn message_keys(source: &str) -> Vec<String> {
    use fluent_syntax::ast::Entry;
    let resource = match fluent_syntax::parser::parse(source) {
        Ok(resource) => resource,
        Err((resource, _)) => resource,
    };
    resource
        .body
        .iter()
        .filter_map(|entry| match entry {
            Entry::Message(message) => Some(message.id.name.to_string()),
            _ => None,
        })
        .collect()
}

pub fn builtin() -> &'static Builtin {
    static BUILTIN: OnceLock<Builtin> = OnceLock::new();
    BUILTIN.get_or_init(|| Builtin::new(SOURCES).expect("SDUI built-in catalogs parse"))
}

/// 缺省文案：render 时按 page 的 locale 解析。
pub(crate) fn msg(key: &'static str) -> crate::Closure<String> {
    crate::Closure::new(move |ctx| ctx.sdui(key))
}

/// 数量参数：数字参与 Fluent 复数选择，其余按单元格文本原样插入。
pub(crate) fn number_arg(value: Option<&serde_json::Value>) -> MessageArg {
    match value.and_then(serde_json::Value::as_f64) {
        Some(number) => MessageArg::Number(number),
        None => MessageArg::Text(crate::cell_text(value)),
    }
}

pub(crate) fn count(ctx: &crate::ClosureCtx<'_>, key: &str, count: usize) -> String {
    ctx.sdui_with(key, &[("count", MessageArg::Number(count as f64))])
}

/// 预装 SDUI 文案的目录构建器：应用再用 `override_sources` 加上自己的 FTL 后交给 runtime，
/// 同名 key 由应用条目替换。
pub fn catalog() -> Result<CatalogBuilder, I18nError> {
    Catalog::builder().add_sources(SOURCES)
}
