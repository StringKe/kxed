//! 调试条三语（`en`、`hi`、`zh-CN`）内建 Fluent 文案目录。

use kxed_i18n::{Catalog, I18n, Locale};
use std::collections::BTreeMap;
use std::sync::OnceLock;

const EN_FTL: &str = include_str!("en.ftl");
const HI_FTL: &str = include_str!("hi.ftl");
const ZH_CN_FTL: &str = include_str!("zh-CN.ftl");

pub(crate) const BUILTIN_SOURCES: &[(&str, &str)] =
    &[("en", EN_FTL), ("hi", HI_FTL), ("zh-CN", ZH_CN_FTL)];

const KEYS: &[&str] = &[
    "debug-bar-title",
    "debug-bar-expand",
    "debug-bar-collapse",
    "debug-bar-refresh",
    "debug-bar-clear",
    "debug-bar-search-placeholder",
    "debug-bar-empty",
    "debug-bar-loading",
    "debug-bar-truncated",
    "debug-bar-warnings",
    "debug-bar-duplicates",
    "debug-bar-top-spans",
    "debug-bar-details",
    "debug-bar-no-entries",
    "debug-panel-timeline",
    "debug-panel-logs",
    "debug-panel-business",
    "debug-panel-sql",
    "debug-panel-livecell",
    "debug-panel-cedar",
    "debug-panel-session",
    "debug-panel-cache",
    "debug-panel-redis",
    "debug-panel-http-client",
    "debug-panel-outbox",
    "debug-panel-i18n",
    "debug-panel-web-ssr",
    "debug-col-time",
    "debug-col-duration",
    "debug-col-type",
    "debug-col-summary",
    "debug-col-level",
    "debug-col-target",
    "debug-col-message",
    "debug-col-status",
    "debug-col-sql",
    "debug-col-rows",
    "debug-col-backend",
    "debug-col-stage",
    "debug-col-channel",
    "debug-col-bytes",
    "debug-col-op",
    "debug-col-key",
    "debug-col-hit",
    "debug-col-action",
    "debug-col-resource",
    "debug-col-decision",
    "debug-col-url",
    "debug-col-locale",
    "debug-card-status",
    "debug-card-duration",
    "debug-card-spans",
    "debug-card-bytes",
    "debug-card-errors",
    "debug-card-warns",
    "debug-card-queries",
    "debug-card-slow",
    "debug-card-duplicates",
    "debug-card-hit-rate",
    "debug-section-request",
];

fn i18n_engine() -> &'static I18n {
    static ENGINE: OnceLock<I18n> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut builder = Catalog::builder();
        let mut supported = Vec::with_capacity(BUILTIN_SOURCES.len());
        for &(tag, src) in BUILTIN_SOURCES {
            builder = builder
                .add_ftl(tag, src)
                .expect("valid builtin debug_bar FTL");
            supported.push(Locale::parse(tag).expect("valid builtin locale"));
        }
        let catalog = builder.build();
        I18n::new(catalog, Locale::en(), supported).expect("valid builtin debug_bar i18n")
    })
}

/// 导出指定 locale 的完整调试条 UI 文案键值表，供前端渲染使用。
pub(crate) fn export_dictionary(raw_locale: &str) -> BTreeMap<String, String> {
    let locale = Locale::parse(raw_locale).unwrap_or_else(|_| Locale::en());
    let engine = i18n_engine();
    let mut dict = BTreeMap::new();
    for &key in KEYS {
        let value = engine.t(&locale, key);
        dict.insert(key.to_owned(), value);
    }
    dict
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn extract_keys(source: &str) -> BTreeSet<String> {
        source
            .lines()
            .filter_map(|line| {
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    return None;
                }
                let (key, _) = trimmed.split_once('=')?;
                Some(key.trim().to_owned())
            })
            .collect()
    }

    #[test]
    fn three_locales_have_exact_key_parity() {
        let expected: BTreeSet<String> = KEYS.iter().map(|k| (*k).to_owned()).collect();
        for &(tag, src) in BUILTIN_SOURCES {
            let found = extract_keys(src);
            assert_eq!(found, expected, "key mismatch for locale {tag}");
            let locale = Locale::parse(tag).unwrap();
            let catalog = Catalog::builder().add_ftl(tag, src).unwrap().build();
            let single = I18n::new(catalog, locale.clone(), vec![locale.clone()]).unwrap();
            for &key in KEYS {
                let rendered = single.t(&locale, key);
                assert!(
                    !rendered.trim().is_empty(),
                    "empty value for {key} in {tag}"
                );
                assert_ne!(rendered, key, "missing translation for {key} in {tag}");
            }
        }
    }
}
