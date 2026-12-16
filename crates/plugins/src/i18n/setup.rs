use crate::i18n::config::LocaleNegotiation;
use crate::i18n::route_policy::RouteLocaleRule;
use kxed_i18n::{negotiate, Catalog, I18n, Locale, LocaleInputs, LOCALE_COOKIE};
use std::collections::BTreeMap;
use std::sync::Arc;

/// 请求语言的协商设置：`i18n.default_locale`、`i18n.supported`、`i18n.negotiation` 与取文案的目录。
/// `I18nPlugin` 在 start 时按 `i18n.dir` 提供它；未注册 `I18nPlugin` 时由 `LivecellPlugin` 补一份，保证 API 与页面协商一致。
#[derive(Debug)]
pub struct LanguageSetup {
    default: Locale,
    supported: Vec<Locale>,
    pub(crate) catalog: Option<Arc<Catalog>>,
    site_catalogs: BTreeMap<String, Arc<Catalog>>,
    route_rules: Vec<RouteLocaleRule>,
    cookie_name: String,
    negotiation: LocaleNegotiation,
}

impl LanguageSetup {
    pub fn new(default: Locale, supported: Vec<Locale>, catalog: Option<Arc<Catalog>>) -> Self {
        Self {
            default,
            supported,
            catalog,
            site_catalogs: BTreeMap::new(),
            route_rules: Vec::new(),
            cookie_name: LOCALE_COOKIE.to_owned(),
            negotiation: LocaleNegotiation::AcceptLanguage,
        }
    }

    #[must_use]
    pub fn with_cookie_name(mut self, name: impl Into<String>) -> Self {
        self.cookie_name = name.into();
        self
    }

    #[must_use]
    pub fn with_negotiation(mut self, negotiation: LocaleNegotiation) -> Self {
        self.negotiation = negotiation;
        self
    }

    /// 绑定按站点词库域索引的分层词库表（由 `I18nPlugin` 在启动时注入）。
    #[must_use]
    pub fn with_site_catalogs(mut self, catalogs: BTreeMap<String, Arc<Catalog>>) -> Self {
        self.site_catalogs = catalogs;
        self
    }

    /// 绑定按路径前缀排序的独立路由多语言规则表（最长前缀优先）。
    #[must_use]
    pub fn with_route_locale_rules(mut self, mut rules: Vec<RouteLocaleRule>) -> Self {
        rules.sort_by_key(|rule| std::cmp::Reverse(rule.prefix().len()));
        self.route_rules = rules;
        self
    }

    /// 查找匹配指定请求路径的最长前缀路由多语言规则。
    pub fn match_route_locale(&self, path: &str) -> Option<&RouteLocaleRule> {
        self.route_rules.iter().find(|rule| rule.matches_path(path))
    }

    pub fn site_catalog(&self, name: &str) -> Option<Arc<Catalog>> {
        self.site_catalogs.get(name).cloned()
    }

    pub fn cookie_name(&self) -> &str {
        &self.cookie_name
    }

    pub const fn negotiation(&self) -> LocaleNegotiation {
        self.negotiation
    }

    pub fn default_locale(&self) -> &Locale {
        &self.default
    }

    pub fn supported(&self) -> &[Locale] {
        &self.supported
    }

    pub fn negotiate(&self, inputs: LocaleInputs<'_>) -> Locale {
        negotiate(
            self.negotiation.filter_inputs(inputs),
            &self.supported,
            &self.default,
        )
    }
}

impl From<&I18n> for LanguageSetup {
    fn from(i18n: &I18n) -> Self {
        Self::new(
            i18n.default_locale().clone(),
            i18n.supported().to_vec(),
            Some(i18n.shared_catalog()),
        )
    }
}
