use super::{I18nError, Locale};
use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentArgs, FluentResource, FluentValue};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, OnceLock};

/// 一切回退的终点：目录里查不到的 key 先找英文，再原样返回 key。
pub(crate) fn fallback() -> &'static Locale {
    static EN: OnceLock<Locale> = OnceLock::new();
    EN.get_or_init(Locale::en)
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

pub struct Catalog {
    bundles: HashMap<Locale, FluentBundle<FluentResource>>,
    missing: Mutex<BTreeMap<Locale, u64>>,
    missing_warnings: crate::WarnWindow,
}

/// 构建期逐份加入 FTL 源。任何语法错误或重复定义都让构建失败，
/// 不带着残缺目录启动后在页面上显示 key。
#[derive(Default)]
pub struct CatalogBuilder {
    bundles: HashMap<Locale, FluentBundle<FluentResource>>,
}

impl CatalogBuilder {
    pub fn add_ftl(mut self, locale: &str, source: impl Into<String>) -> Result<Self, I18nError> {
        let locale = Locale::parse(locale)?;
        let resource =
            FluentResource::try_new(source.into()).map_err(|(_, errors)| I18nError::Syntax {
                locale: locale.to_string(),
                errors: join(errors.iter()),
            })?;
        let bundle = self.bundles.entry(locale.clone()).or_insert_with(|| {
            let mut bundle = FluentBundle::new_concurrent(vec![locale.id()]);
            // 隔离符 U+2068/U+2069 会混进 HTML 属性与比较逻辑，服务端渲染不需要它。
            bundle.set_use_isolating(false);
            bundle
        });
        bundle
            .add_resource(resource)
            .map_err(|errors| I18nError::Duplicate {
                locale: locale.to_string(),
                errors: join(errors.iter()),
            })?;
        Ok(self)
    }

    pub fn build(self) -> Catalog {
        Catalog {
            bundles: self.bundles,
            missing: Mutex::new(BTreeMap::new()),
            missing_warnings: Default::default(),
        }
    }
}

fn join<T: std::fmt::Display>(errors: impl Iterator<Item = T>) -> String {
    errors
        .map(|error| error.to_string())
        .collect::<Vec<_>>()
        .join("; ")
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

    pub fn message(&self, locale: &Locale, key: &str) -> String {
        self.message_with(locale, key, &[])
    }

    /// 查找顺序：请求的 locale、英文、key 本身。最后一步计入
    /// `kxed_livecell_i18n_missing_total{locale}`，页面照常渲染。
    pub fn message_with(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> String {
        for candidate in [locale, fallback()] {
            if let Some(text) = self.format(candidate, key, args) {
                return text;
            }
        }
        self.record_missing(locale, key);
        key.to_string()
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
        let text = bundle.format_pattern(pattern, fluent_args.as_ref(), &mut errors);
        Some(text.into_owned())
    }

    fn record_missing(&self, locale: &Locale, key: &str) {
        *self
            .missing
            .lock()
            .expect("Livecell i18n missing counter")
            .entry(locale.clone())
            .or_default() += 1;
        if let Some(suppressed) = self.missing_warnings.admit() {
            tracing::warn!(target: "kxed::livecell", %locale, key, suppressed, "livecell message key is missing from the catalog");
        }
    }

    /// 按 locale 的缺 key 累计次数，宿主据此输出 metrics。
    pub fn missing_total(&self) -> Vec<(Locale, u64)> {
        self.missing
            .lock()
            .expect("Livecell i18n missing counter")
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
            .finish()
    }
}
