use crate::catalog::{join_errors, new_bundle};
use crate::export::format_bundle_static;
use crate::ftl::extract_messages;
use crate::{Catalog, I18nError, Locale, MessageArg};
use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::FluentResource;
use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::sync::Arc;

/// 只读文案查找契约：由静态 [`Catalog`] 与动态 [`OverlayCatalog`] 共同实现，供 [`I18n`](crate::I18n) 无感热替换。
pub trait CatalogLookup: Send + Sync + fmt::Debug {
    fn fallback(&self) -> &Locale;

    fn get(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> Option<String>;

    fn get_exact(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> Option<String>;

    fn message(&self, locale: &Locale, key: &str) -> String {
        self.message_with(locale, key, &[])
    }

    fn message_with(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> String;
}

impl CatalogLookup for Catalog {
    fn fallback(&self) -> &Locale {
        Catalog::fallback(self)
    }

    fn get(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> Option<String> {
        Catalog::get(self, locale, key, args)
    }

    fn get_exact(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> Option<String> {
        Catalog::get_exact(self, locale, key, args)
    }

    fn message_with(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> String {
        Catalog::message_with(self, locale, key, args)
    }
}

/// 仅持有已编译覆盖 bundle 的轻量图层，不反向引用 [`Catalog`] 以避免循环引用。
pub(crate) struct OverlayLayer {
    bundles: HashMap<Locale, FluentBundle<FluentResource>>,
    keys: HashMap<Locale, BTreeSet<String>>,
    dynamic_keys: HashMap<Locale, BTreeSet<String>>,
    entry_count: usize,
}

impl OverlayLayer {
    pub(crate) fn empty() -> Self {
        Self {
            bundles: HashMap::new(),
            keys: HashMap::new(),
            dynamic_keys: HashMap::new(),
            entry_count: 0,
        }
    }

    pub(crate) fn format_with(
        &self,
        metrics_sink: &Catalog,
        locale: &Locale,
        key: &str,
        args: &[(&str, MessageArg)],
    ) -> Option<String> {
        let bundle = self.bundles.get(locale)?;
        metrics_sink.format_bundle(bundle, locale, key, args)
    }

    pub(crate) fn collect_keys_with_prefix(
        &self,
        locale: &Locale,
        prefix: &str,
        out: &mut BTreeSet<String>,
    ) {
        if let Some(keys) = self.keys.get(locale) {
            for key in keys {
                if key.starts_with(prefix) {
                    out.insert(key.clone());
                }
            }
        }
    }

    /// 尝试格式化覆盖层中的纯静态 key：`None` 表示未定义，`Some(None)` 表示含动态变量跳过导出，`Some(Some(text))` 可直接导出。
    pub(crate) fn try_export_static(&self, locale: &Locale, key: &str) -> Option<Option<String>> {
        let bundle = self.bundles.get(locale)?;
        let message = bundle.get_message(key)?;
        message.value()?;
        if self
            .dynamic_keys
            .get(locale)
            .is_some_and(|set| set.contains(key))
        {
            return Some(None);
        }
        Some(format_bundle_static(bundle, &message))
    }

    pub(crate) fn len(&self) -> usize {
        self.entry_count
    }

    fn locales(&self) -> Vec<Locale> {
        let mut locales: Vec<_> = self.bundles.keys().cloned().collect();
        locales.sort();
        locales
    }
}

/// 在静态 [`Catalog`] 之上的运行时动态覆盖层：不重建基础静态目录，查词时先查覆盖层再回退基础目录，完整支持 Fluent 插值与回退链。
pub struct OverlayCatalog {
    base: Arc<Catalog>,
    layer: Arc<OverlayLayer>,
}

impl OverlayCatalog {
    pub fn new(base: Arc<Catalog>) -> Self {
        Self {
            base,
            layer: Arc::new(OverlayLayer::empty()),
        }
    }

    /// 从 `(locale, key, value)` 条目集合编译覆盖层，任何非法 locale 或非法 FTL 语法都会拒绝构建。
    pub fn from_entries<I, L, K, V>(base: Arc<Catalog>, entries: I) -> Result<Self, I18nError>
    where
        I: IntoIterator<Item = (L, K, V)>,
        L: AsRef<str>,
        K: AsRef<str>,
        V: AsRef<str>,
    {
        let mut parsed = Vec::new();
        for (locale, key, value) in entries {
            let locale = Locale::parse(locale.as_ref())?;
            parsed.push((locale, key.as_ref().to_owned(), value.as_ref().to_owned()));
        }
        Self::from_locale_entries(base, parsed)
    }

    /// 使用已解析的 [`Locale`] 批量编译覆盖层，供数据库快照重载复用。
    pub fn from_locale_entries<I>(base: Arc<Catalog>, entries: I) -> Result<Self, I18nError>
    where
        I: IntoIterator<Item = (Locale, String, String)>,
    {
        let mut bundles: HashMap<Locale, FluentBundle<FluentResource>> = HashMap::new();
        let mut keys: HashMap<Locale, BTreeSet<String>> = HashMap::new();
        let mut dynamic_keys: HashMap<Locale, BTreeSet<String>> = HashMap::new();
        let mut entry_count = 0usize;
        for (locale, key, value) in entries {
            let resource = compile_message_resource(&locale, &key, &value)?;
            let parsed = extract_messages(resource.source());
            let is_dynamic = parsed.iter().any(|msg| !msg.variables.is_empty());
            let bundle = bundles
                .entry(locale.clone())
                .or_insert_with(|| new_bundle(&locale));
            bundle.add_resource_overriding(resource);
            keys.entry(locale.clone()).or_default().insert(key.clone());
            let dyn_set = dynamic_keys.entry(locale).or_default();
            if is_dynamic {
                dyn_set.insert(key);
            } else {
                dyn_set.remove(&key);
            }
            entry_count += 1;
        }
        Ok(Self {
            base,
            layer: Arc::new(OverlayLayer {
                bundles,
                keys,
                dynamic_keys,
                entry_count,
            }),
        })
    }

    pub fn base(&self) -> &Arc<Catalog> {
        &self.base
    }

    pub fn len(&self) -> usize {
        self.layer.len()
    }

    pub fn is_empty(&self) -> bool {
        self.layer.len() == 0
    }

    pub fn fallback(&self) -> &Locale {
        self.base.fallback()
    }

    pub fn message(&self, locale: &Locale, key: &str) -> String {
        self.message_with(locale, key, &[])
    }

    pub fn message_with(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> String {
        self.get(locale, key, args).unwrap_or_else(|| {
            self.base.record_miss(locale, key);
            key.to_string()
        })
    }

    /// 沿 `[locale, fallback, en]` 逐语言先查覆盖层再查基础目录，保证目标语言的静态文案不被回退语言的覆盖层抢占。
    pub fn get(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> Option<String> {
        let english = Locale::en();
        let mut tried: Vec<&Locale> = Vec::with_capacity(3);
        for candidate in [locale, self.base.fallback(), &english] {
            if tried.contains(&candidate) {
                continue;
            }
            tried.push(candidate);
            if let Some(text) = self.get_exact(candidate, key, args) {
                return Some(text);
            }
        }
        None
    }

    pub fn get_exact(
        &self,
        locale: &Locale,
        key: &str,
        args: &[(&str, MessageArg)],
    ) -> Option<String> {
        self.layer
            .format_with(&self.base, locale, key, args)
            .or_else(|| self.base.format_static(locale, key, args))
    }

    pub(crate) fn layer(&self) -> Arc<OverlayLayer> {
        Arc::clone(&self.layer)
    }
}

impl CatalogLookup for OverlayCatalog {
    fn fallback(&self) -> &Locale {
        OverlayCatalog::fallback(self)
    }

    fn get(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> Option<String> {
        OverlayCatalog::get(self, locale, key, args)
    }

    fn get_exact(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> Option<String> {
        OverlayCatalog::get_exact(self, locale, key, args)
    }

    fn message_with(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> String {
        OverlayCatalog::message_with(self, locale, key, args)
    }
}

impl fmt::Debug for OverlayCatalog {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OverlayCatalog")
            .field("base", &self.base)
            .field("override_locales", &self.layer.locales())
            .field("override_entries", &self.layer.entry_count)
            .finish()
    }
}

/// 强校验单条动态翻译的 key 与 FTL 语法：禁止非法标识符、空值、多条注入与损坏语法。
pub fn validate_message_ftl(locale: &Locale, key: &str, value: &str) -> Result<(), I18nError> {
    compile_message_resource(locale, key, value).map(drop)
}

fn compile_message_resource(
    locale: &Locale,
    key: &str,
    value: &str,
) -> Result<FluentResource, I18nError> {
    let syntax_error = |errors: String| I18nError::Syntax {
        locale: locale.to_string(),
        errors,
    };
    if !is_valid_message_key(key) {
        return Err(syntax_error(format!(
            "`{key}` is not a valid Fluent message identifier"
        )));
    }
    if value.trim().is_empty() {
        return Err(syntax_error(format!(
            "message `{key}` value must not be empty"
        )));
    }
    let source = format_message_source(key, value);
    let resource = FluentResource::try_new(source.clone())
        .map_err(|(_, errors)| syntax_error(join_errors(errors.iter())))?;
    // 严格限定单条覆盖只能产生恰好一条指定 key 的有效消息，防止换行缩进逃逸注入额外词条。
    if resource.entries().count() != 1 {
        return Err(syntax_error(format!(
            "message `{key}` must define exactly one Fluent message"
        )));
    }
    let mut probe = new_bundle(locale);
    probe.add_resource_overriding(resource);
    let has_value = probe
        .get_message(key)
        .and_then(|message| message.value())
        .is_some();
    if !has_value {
        return Err(syntax_error(format!(
            "message `{key}` does not produce a Fluent value pattern"
        )));
    }
    FluentResource::try_new(source).map_err(|(_, errors)| syntax_error(join_errors(errors.iter())))
}

fn is_valid_message_key(key: &str) -> bool {
    let mut bytes = key.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

pub(crate) fn format_message_source(key: &str, value: &str) -> String {
    let normalized = value.replace("\r\n", "\n").replace('\r', "\n");
    if !normalized.contains('\n') {
        return format!("{key} = {normalized}\n");
    }
    let mut source = String::with_capacity(key.len() + normalized.len() + 32);
    source.push_str(key);
    source.push_str(" =\n");
    for line in normalized.split('\n') {
        if !line.is_empty() {
            source.push_str("    ");
            source.push_str(line);
        }
        source.push('\n');
    }
    source
}
