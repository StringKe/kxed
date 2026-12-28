use crate::direction::unisolate_numbers;
use crate::format::fluent::{DATETIME, NUMBER, format_value, take_rejection};
use crate::ftl::extract_messages;
use crate::overlay::OverlayLayer;
use crate::{I18nError, Locale, MessageArg};
use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentArgs, FluentResource, FluentValue};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

/// 构建期逐份加入 FTL 源。任何语法错误或重复定义都让构建失败，不带着残缺目录启动后在响应或页面里出现 key。
#[derive(Default)]
pub struct CatalogBuilder {
    bundles: HashMap<Locale, FluentBundle<FluentResource>>,
    keys: HashMap<Locale, BTreeSet<String>>,
    dynamic_keys: HashMap<Locale, BTreeSet<String>>,
}

impl CatalogBuilder {
    pub fn add_ftl(mut self, locale: &str, source: impl Into<String>) -> Result<Self, I18nError> {
        let (locale, resource) = parse(locale, source.into())?;
        let parsed = extract_messages(resource.source());
        self.bundle(&locale)
            .add_resource(resource)
            .map_err(|errors| I18nError::Duplicate {
                locale: locale.to_string(),
                errors: join_errors(errors.iter()),
            })?;
        self.record_parsed_keys(&locale, parsed);
        Ok(self)
    }

    /// 逐份加入 `(locale, FTL)`，与编译进 `include_str!` 的源表同形。
    pub fn add_sources(self, sources: &[(&str, &str)]) -> Result<Self, I18nError> {
        sources.iter().try_fold(self, |builder, (locale, source)| {
            builder.add_ftl(locale, *source)
        })
    }

    /// 与 [`CatalogBuilder::add_sources`] 同形，同一语言里已有的同名 key 被这里的条目替换：组件库预装的内置文案由应用覆盖。源表自身的重复定义要在构造它时检查。
    pub fn override_sources(mut self, sources: &[(&str, &str)]) -> Result<Self, I18nError> {
        for (locale, source) in sources {
            let (locale, resource) = parse(locale, source.to_string())?;
            let parsed = extract_messages(resource.source());
            self.bundle(&locale).add_resource_overriding(resource);
            self.record_parsed_keys(&locale, parsed);
        }
        Ok(self)
    }

    fn record_parsed_keys(&mut self, locale: &Locale, parsed: Vec<crate::ftl::ParsedMessage>) {
        let keys = self.keys.entry(locale.clone()).or_default();
        let dynamic = self.dynamic_keys.entry(locale.clone()).or_default();
        for message in parsed {
            if !message.has_value {
                continue;
            }
            keys.insert(message.key.clone());
            if message.variables.is_empty() {
                dynamic.remove(&message.key);
            } else {
                dynamic.insert(message.key);
            }
        }
    }

    fn bundle(&mut self, locale: &Locale) -> &mut FluentBundle<FluentResource> {
        self.bundles
            .entry(locale.clone())
            .or_insert_with(|| new_bundle(locale))
    }

    pub fn build(self) -> Catalog {
        Catalog {
            data: RwLock::new(Arc::new(CatalogData {
                bundles: self.bundles,
                keys: self.keys,
                dynamic_keys: self.dynamic_keys,
            })),
            fallback: Locale::en(),
            misses: Mutex::new(BTreeMap::new()),
            format_errors: Mutex::default(),
            has_overlay: AtomicBool::new(false),
            overlay: RwLock::new(None),
        }
    }
}

pub(crate) struct CatalogData {
    pub(crate) bundles: HashMap<Locale, FluentBundle<FluentResource>>,
    pub(crate) keys: HashMap<Locale, BTreeSet<String>>,
    pub(crate) dynamic_keys: HashMap<Locale, BTreeSet<String>>,
}

pub(crate) fn new_bundle(locale: &Locale) -> FluentBundle<FluentResource> {
    let mut bundle = FluentBundle::new_concurrent(vec![locale.id()]);
    // LTR 关闭隔离符，避免它污染 JSON/HTML 属性。RTL 开启 FSI/PDI 双向隔离符，
    // 英文与 URL 混排时不反转；纯数字上的隔离符由 `unisolate_numbers` 去掉。
    bundle.set_use_isolating(locale.direction().is_rtl());
    bundle.set_formatter(Some(format_value));
    bundle
        .add_function("NUMBER", NUMBER)
        .expect("a new bundle has no NUMBER function yet");
    bundle
        .add_function("DATETIME", DATETIME)
        .expect("a new bundle has no DATETIME function yet");
    bundle
}

fn parse(locale: &str, source: String) -> Result<(Locale, FluentResource), I18nError> {
    let locale = Locale::parse(locale)?;
    let resource = FluentResource::try_new(source).map_err(|(_, errors)| I18nError::Syntax {
        locale: locale.to_string(),
        errors: join_errors(errors.iter()),
    })?;
    Ok((locale, resource))
}

pub(crate) fn join_errors<T: std::fmt::Display>(errors: impl Iterator<Item = T>) -> String {
    errors
        .map(|error| error.to_string())
        .collect::<Vec<_>>()
        .join("; ")
}

/// 按 locale 分组的 Fluent 目录。回退语言在装进 [`I18n`](crate::I18n) 时绑定为默认语言，单独使用时是 `en`。
pub struct Catalog {
    data: RwLock<Arc<CatalogData>>,
    pub(crate) fallback: Locale,
    misses: Mutex<BTreeMap<Locale, u64>>,
    format_errors: Mutex<FormatErrors>,
    has_overlay: AtomicBool,
    overlay: RwLock<Option<Arc<OverlayLayer>>>,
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

    pub(crate) fn snapshot(&self) -> Arc<CatalogData> {
        Arc::clone(&self.data.read().unwrap_or_else(|e| e.into_inner()))
    }

    pub(crate) fn active_overlay(&self) -> Option<Arc<OverlayLayer>> {
        self.has_overlay
            .load(Ordering::Acquire)
            .then(|| {
                self.overlay
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
            })
            .flatten()
    }

    /// 原子替换底层静态词库快照（保留回退语种、指标计数与动态覆盖层），供开发态热重载复用。
    pub fn replace_from(&self, replacement: Catalog) {
        let next = replacement.snapshot();
        *self.data.write().unwrap_or_else(|e| e.into_inner()) = next;
    }

    pub fn is_empty(&self) -> bool {
        self.snapshot().bundles.is_empty()
    }

    pub fn contains(&self, locale: &Locale) -> bool {
        self.snapshot().bundles.contains_key(locale)
    }

    pub fn locales(&self) -> Vec<Locale> {
        let data = self.snapshot();
        let mut locales: Vec<_> = data.bundles.keys().cloned().collect();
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

    pub(crate) fn install_overlay(&self, layer: Option<Arc<OverlayLayer>>) {
        let active = layer.is_some();
        *self.overlay.write().unwrap_or_else(|e| e.into_inner()) = layer;
        self.has_overlay.store(active, Ordering::Release);
    }

    pub fn message(&self, locale: &Locale, key: &str) -> String {
        self.message_with(locale, key, &[])
    }

    /// 查找顺序：请求的 locale、回退语言、`en`、key 本身。最后一步按请求的 locale 计入 [`Catalog::miss_total`]，调用方照常得到字符串。
    pub fn message_with(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> String {
        self.get(locale, key, args).unwrap_or_else(|| {
            self.record_miss(locale, key);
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
        if self.has_overlay.load(Ordering::Acquire) {
            let layer = self
                .overlay
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if let Some(text) = layer.and_then(|layer| layer.format_with(self, locale, key, args)) {
                return Some(text);
            }
        }
        self.format_static(locale, key, args)
    }

    pub(crate) fn format_static(
        &self,
        locale: &Locale,
        key: &str,
        args: &[(&str, MessageArg)],
    ) -> Option<String> {
        let data = self.snapshot();
        let bundle = data.bundles.get(locale)?;
        self.format_bundle(bundle, locale, key, args)
    }

    pub(crate) fn format_bundle(
        &self,
        bundle: &FluentBundle<FluentResource>,
        locale: &Locale,
        key: &str,
        args: &[(&str, MessageArg)],
    ) -> Option<String> {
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
        take_rejection();
        let text = bundle.format_pattern(pattern, fluent_args.as_ref(), &mut errors);
        let mut error = join_errors(errors.iter());
        if let Some(rejected) = take_rejection() {
            error = if error.is_empty() {
                rejected.to_owned()
            } else {
                format!("{error}; {rejected}")
            };
        }
        if !error.is_empty() {
            self.record_format_errors(locale, key, &error);
        }
        Some(unisolate_numbers(text.into_owned()))
    }

    /// 少传参数、用了没注册的函数或 NUMBER 收到非数字时 Fluent 照样给出带占位的文本；记在定义这条文案的 locale 上，每个 key 只在第一次写 warn。
    fn record_format_errors(&self, locale: &Locale, key: &str, error: &str) {
        let mut failed = self.format_errors.lock().unwrap_or_else(|e| e.into_inner());
        let first = failed.keys.insert((locale.clone(), key.to_string()));
        *failed.totals.entry(locale.clone()).or_default() += 1;
        if first {
            tracing::warn!(target: "kxed::i18n", %locale, key, %error, "message failed to format");
        }
    }

    /// 按 locale 的格式化出错累计次数，与 [`Catalog::miss_total`] 同形，宿主据此输出 metrics。
    pub fn format_error_total(&self) -> Vec<(Locale, u64)> {
        let guard = self.format_errors.lock().unwrap_or_else(|e| e.into_inner());
        guard.totals.iter().map(|(l, c)| (l.clone(), *c)).collect()
    }

    /// 每个 locale 只在第一次缺 key 时写 warn，之后只累计次数，缺 key 的请求再多也不会刷屏。
    pub(crate) fn record_miss(&self, locale: &Locale, key: &str) {
        let mut misses = self.misses.lock().unwrap_or_else(|e| e.into_inner());
        let count = misses.entry(locale.clone()).or_default();
        *count += 1;
        if *count == 1 {
            tracing::warn!(target: "kxed::i18n", %locale, key, "message key is missing from the catalog");
        }
    }

    /// 按 locale 的缺 key 累计次数，宿主据此输出 metrics。
    pub fn miss_total(&self) -> Vec<(Locale, u64)> {
        self.misses
            .lock()
            .unwrap_or_else(|e| e.into_inner())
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
