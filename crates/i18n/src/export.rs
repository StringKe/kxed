use crate::format::fluent::take_rejection;
use crate::{Catalog, Locale};
use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentMessage, FluentResource};
use std::collections::{BTreeMap, BTreeSet};

impl Catalog {
    /// 按前缀导出该语种及回退链中无外部变量引用（纯静态）的格式化文案，供前端 JS 消费。
    /// 跳过含 `$var` 动态插值的条目，且不污染缺 key 或格式化错误指标。
    pub fn export_prefix(&self, locale: &Locale, prefix: &str) -> BTreeMap<String, String> {
        let data = self.snapshot();
        let overlay = self.active_overlay();

        let english = Locale::en();
        let mut chain: Vec<&Locale> = Vec::with_capacity(3);
        for candidate in [locale, &self.fallback, &english] {
            if !chain.contains(&candidate) {
                chain.push(candidate);
            }
        }

        let mut candidate_keys = BTreeSet::new();
        for candidate in &chain {
            if let Some(layer) = overlay.as_deref() {
                layer.collect_keys_with_prefix(candidate, prefix, &mut candidate_keys);
            }
            if let Some(keys) = data.keys.get(*candidate) {
                for key in keys {
                    if key.starts_with(prefix) {
                        candidate_keys.insert(key.clone());
                    }
                }
            }
        }

        let mut exported = BTreeMap::new();
        for key in candidate_keys {
            for candidate in &chain {
                if let Some(layer) = overlay.as_deref() {
                    if let Some(result) = layer.try_export_static(candidate, &key) {
                        if let Some(text) = result {
                            exported.insert(key.clone(), text);
                        }
                        break;
                    }
                }
                if let Some(bundle) = data.bundles.get(*candidate) {
                    if let Some(message) = bundle.get_message(&key) {
                        if message.value().is_some() {
                            let is_dynamic = data
                                .dynamic_keys
                                .get(*candidate)
                                .is_some_and(|set| set.contains(&key));
                            if !is_dynamic {
                                if let Some(text) = format_bundle_static(bundle, &message) {
                                    exported.insert(key.clone(), text);
                                }
                            }
                            break;
                        }
                    }
                }
            }
        }

        exported
    }
}

/// 静默格式化无参文案：仅当无任何解析/函数错误（例如缺 `$var`）时返回 `Some(text)`，不记录错误指标。
pub(crate) fn format_bundle_static(
    bundle: &FluentBundle<FluentResource>,
    message: &FluentMessage<'_>,
) -> Option<String> {
    let value = message.value()?;
    let mut errors = Vec::new();
    take_rejection();
    let text = bundle.format_pattern(value, None, &mut errors);
    if !errors.is_empty() || take_rejection().is_some() {
        return None;
    }
    Some(text.into_owned())
}
