use crate::{I18nError, Locale};
use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentArgs, FluentResource, FluentValue};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Mutex;

thread_local! {
    /// 内建 NUMBER 收到非数字时 Fluent 只写占位、不报错；`format_pattern` 是同步调用，按线程记下这次格式化里有没有发生。
    static NUMBER_REJECTED: Cell<bool> = const { Cell::new(false) };
}

#[allow(non_snake_case)]
fn NUMBER<'a>(positional: &[FluentValue<'a>], named: &FluentArgs) -> FluentValue<'a> {
    let value = fluent_bundle::builtins::NUMBER(positional, named);
    if matches!(value, FluentValue::Error) {
        NUMBER_REJECTED.set(true);
    }
    value
}

/// 文案插值参数。数字参数参与 Fluent 的复数规则选择。
#[derive(Clone, Debug, PartialEq)]
pub enum MessageArg {
    Text(String),
    Number(f64),
}

impl From<&str> for MessageArg {
    fn from(value: &str) -> Self {
        Self::Text(value.to_string())
    }
}

impl From<String> for MessageArg {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<f64> for MessageArg {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl From<i64> for MessageArg {
    fn from(value: i64) -> Self {
        Self::Number(value as f64)
    }
}

/// 构建期逐份加入 FTL 源。任何语法错误或重复定义都让构建失败，不带着残缺目录启动后在响应或页面里出现 key。
#[derive(Default)]
pub struct CatalogBuilder {
    bundles: HashMap<Locale, FluentBundle<FluentResource>>,
}

impl CatalogBuilder {
    pub fn add_ftl(mut self, locale: &str, source: impl Into<String>) -> Result<Self, I18nError> {
        let (locale, resource) = parse(locale, source.into())?;
        self.bundle(&locale)
            .add_resource(resource)
            .map_err(|errors| I18nError::Duplicate {
                locale: locale.to_string(),
                errors: join(errors.iter()),
            })?;
        Ok(self)
    }

    /// 逐份加入 `(locale, FTL)`，与编译进 `include_str!` 的源表同形。
    pub fn add_sources(self, sources: &[(&str, &str)]) -> Result<Self, I18nError> {
        sources.iter().try_fold(self, |builder, (locale, source)| {
            builder.add_ftl(locale, *source)
        })
    }

    /// 与 [`CatalogBuilder::add_sources`] 同形，同一语言里已有的同名 key 被这里的条目替换：
    /// 组件库预装的内置文案由应用覆盖。源表自身的重复定义要在构造它时检查。
    pub fn override_sources(mut self, sources: &[(&str, &str)]) -> Result<Self, I18nError> {
        for (locale, source) in sources {
            let (locale, resource) = parse(locale, source.to_string())?;
            self.bundle(&locale).add_resource_overriding(resource);
        }
        Ok(self)
    }

    fn bundle(&mut self, locale: &Locale) -> &mut FluentBundle<FluentResource> {
        self.bundles.entry(locale.clone()).or_insert_with(|| {
            let mut bundle = FluentBundle::new_concurrent(vec![locale.id()]);
            // 隔离符 U+2068/U+2069 会混进 JSON、HTML 属性与比较逻辑，服务端输出不需要它。
            bundle.set_use_isolating(false);
            bundle
                .add_function("NUMBER", NUMBER)
                .expect("a new bundle has no NUMBER function yet");
            bundle
        })
    }

    pub fn build(self) -> Catalog {
        Catalog {
            bundles: self.bundles,
            fallback: Locale::en(),
            missing: Mutex::new(BTreeMap::new()),
            format_errors: Mutex::default(),
        }
    }
}

fn parse(locale: &str, source: String) -> Result<(Locale, FluentResource), I18nError> {
    let locale = Locale::parse(locale)?;
    let resource = FluentResource::try_new(source).map_err(|(_, errors)| I18nError::Syntax {
        locale: locale.to_string(),
        errors: join(errors.iter()),
    })?;
    Ok((locale, resource))
}

fn join<T: std::fmt::Display>(errors: impl Iterator<Item = T>) -> String {
    errors
        .map(|error| error.to_string())
        .collect::<Vec<_>>()
        .join("; ")
}

/// 按 locale 分组的 Fluent 目录。回退语言在装进 [`I18n`](crate::I18n) 时绑定为默认语言，单独使用时是 `en`。
pub struct Catalog {
    bundles: HashMap<Locale, FluentBundle<FluentResource>>,
    fallback: Locale,
    missing: Mutex<BTreeMap<Locale, u64>>,
    format_errors: Mutex<FormatErrors>,
}

/// `keys` 只装目录里定义过的 key，大小以目录为界。
#[derive(Default)]
struct FormatErrors {
    keys: BTreeSet<(Locale, String)>,
    totals: BTreeMap<Locale, u64>,
}

impl Catalog {
    pub fn builder() -> CatalogBuilder {
        CatalogBuilder::default()
    }

    pub fn empty() -> Self {
        CatalogBuilder::default().build()
    }

    pub fn is_empty(&self) -> bool {
        self.bundles.is_empty()
    }

    pub fn contains(&self, locale: &Locale) -> bool {
        self.bundles.contains_key(locale)
    }

    pub fn locales(&self) -> Vec<Locale> {
        let mut locales: Vec<_> = self.bundles.keys().cloned().collect();
        locales.sort();
        locales
    }

    /// 查不到 key 时先换用的语言。
    pub fn fallback(&self) -> &Locale {
        &self.fallback
    }

    pub(crate) fn bind_fallback(&mut self, fallback: Locale) {
        self.fallback = fallback;
    }

    pub fn message(&self, locale: &Locale, key: &str) -> String {
        self.message_with(locale, key, &[])
    }

    /// 查找顺序：请求的 locale、回退语言、`en`、key 本身。最后一步按请求的 locale 计入 [`Catalog::missing_total`]，调用方照常得到字符串。
    pub fn message_with(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> String {
        self.get(locale, key, args).unwrap_or_else(|| {
            self.record_missing(locale, key);
            key.to_string()
        })
    }

    /// 与 [`Catalog::message_with`] 同一查找顺序，都查不到时返回 `None` 且不计入缺 key，供调用方自带回退文案的可选 key 使用。
    pub fn get(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> Option<String> {
        let english = Locale::en();
        let mut tried: Vec<&Locale> = Vec::with_capacity(3);
        for candidate in [locale, &self.fallback, &english] {
            if tried.contains(&candidate) {
                continue;
            }
            tried.push(candidate);
            if let Some(text) = self.format(candidate, key, args) {
                return Some(text);
            }
        }
        None
    }

    /// 只查这一种语言，不走回退链、不计入缺 key，供多层目录按语言交错查找。
    pub fn get_exact(
        &self,
        locale: &Locale,
        key: &str,
        args: &[(&str, MessageArg)],
    ) -> Option<String> {
        self.format(locale, key, args)
    }

    fn format(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> Option<String> {
        let bundle = self.bundles.get(locale)?;
        let pattern = bundle.get_message(key)?.value()?;
        let fluent_args = (!args.is_empty()).then(|| {
            let mut fluent = FluentArgs::new();
            for (name, value) in args {
                match value {
                    MessageArg::Text(text) => fluent.set(*name, FluentValue::from(text.as_str())),
                    MessageArg::Number(number) => fluent.set(*name, FluentValue::from(*number)),
                }
            }
            fluent
        });
        let mut errors = Vec::new();
        NUMBER_REJECTED.set(false);
        let text = bundle.format_pattern(pattern, fluent_args.as_ref(), &mut errors);
        let mut error = join(errors.iter());
        if NUMBER_REJECTED.take() {
            let rejected = "NUMBER() takes a MessageArg::Number argument";
            error = if error.is_empty() {
                rejected.to_owned()
            } else {
                format!("{error}; {rejected}")
            };
        }
        if !error.is_empty() {
            self.record_format_errors(locale, key, &error);
        }
        Some(text.into_owned())
    }

    /// 少传参数、用了没注册的函数或 NUMBER 收到非数字时 Fluent 照样给出带占位的文本；记在定义这条文案的 locale 上，每个 key 只在第一次写 warn。
    fn record_format_errors(&self, locale: &Locale, key: &str, error: &str) {
        let mut failed = self
            .format_errors
            .lock()
            .expect("i18n format error counter");
        let first = failed.keys.insert((locale.clone(), key.to_string()));
        *failed.totals.entry(locale.clone()).or_default() += 1;
        if first {
            tracing::warn!(target: "kxed::i18n", %locale, key, %error, "message failed to format");
        }
    }

    /// 按 locale 的格式化出错累计次数，与 [`Catalog::missing_total`] 同形，宿主据此输出 metrics。
    pub fn format_error_total(&self) -> Vec<(Locale, u64)> {
        self.format_errors
            .lock()
            .expect("i18n format error counter")
            .totals
            .iter()
            .map(|(locale, count)| (locale.clone(), *count))
            .collect()
    }

    /// 每个 locale 只在第一次缺 key 时写 warn，之后只累计次数，缺 key 的请求再多也不会刷屏。
    fn record_missing(&self, locale: &Locale, key: &str) {
        let mut missing = self.missing.lock().expect("i18n missing counter");
        let count = missing.entry(locale.clone()).or_default();
        *count += 1;
        if *count == 1 {
            tracing::warn!(target: "kxed::i18n", %locale, key, "message key is missing from the catalog");
        }
    }

    /// 按 locale 的缺 key 累计次数，宿主据此输出 metrics。
    pub fn missing_total(&self) -> Vec<(Locale, u64)> {
        self.missing
            .lock()
            .expect("i18n missing counter")
            .iter()
            .map(|(locale, count)| (locale.clone(), *count))
            .collect()
    }
}

impl std::fmt::Debug for Catalog {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Catalog")
            .field("locales", &self.locales())
            .field("fallback", &self.fallback)
            .finish()
    }
}
