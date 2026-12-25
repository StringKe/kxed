//! 并发安全的设备解析器：基于 `ArcSwap` 实现规则集无锁读取与原子热替换，内部使用分片 LRU 缓存热路径结果。

use crate::client_meta::config::DeviceConfig;
use crate::client_meta::device::DeviceError;
use crate::client_meta::device::cache::ShardedLru;
use crate::client_meta::device::client_hints::ClientHints;
use crate::client_meta::device::matcher::match_device;
use crate::client_meta::device::metrics;
use crate::client_meta::device::model::DeviceInfo;
use crate::client_meta::device::rules::{CompiledRuleSet, RuleReloadSummary};
use arc_swap::ArcSwap;
use kxed_core::http::{HeaderMap, header::USER_AGENT};
use kxed_utils::text::truncate_bytes;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CacheKey {
    user_agent: String,
    hints: String,
}

/// 线程安全的设备与浏览器识别引擎。
/// 规则更新经 `ArcSwap` 原子切换并自动清空旧 LRU 缓存，查询中的请求始终看到完整一致的规则版本。
pub struct DeviceDetector {
    rules: ArcSwap<CompiledRuleSet>,
    cache: ShardedLru<CacheKey, DeviceInfo>,
    max_ua_bytes: usize,
    max_rules_bytes: usize,
    builtin_fallback: bool,
}

impl DeviceDetector {
    /// 使用默认内置规则与默认配置构造独立识别器，适合单元测试或纯内存调用。
    pub fn builtin() -> Self {
        Self::from_compiled(CompiledRuleSet::builtin(), &DeviceConfig::default())
    }

    pub(crate) fn from_compiled(rules: CompiledRuleSet, config: &DeviceConfig) -> Self {
        Self {
            rules: ArcSwap::from_pointee(rules),
            cache: ShardedLru::new(config.cache_capacity),
            max_ua_bytes: config.max_ua_bytes,
            max_rules_bytes: config.update.max_rules_bytes,
            builtin_fallback: config.builtin_fallback,
        }
    }

    /// 仅凭 `User-Agent` 字符串解析设备、OS、浏览器、App WebView 与爬虫信息。
    pub fn detect_user_agent(&self, user_agent: &str) -> DeviceInfo {
        self.detect(user_agent, &ClientHints::default())
    }

    /// 从 HTTP 请求头自动提取 `User-Agent` 与全部 `Sec-CH-UA*` Client Hints 并融合识别。
    pub fn detect_headers(&self, headers: &HeaderMap) -> DeviceInfo {
        let user_agent = headers
            .get(USER_AGENT)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        let hints = ClientHints::from_headers(headers);
        self.detect(user_agent, &hints)
    }

    /// 联合 `User-Agent` 与显式构造的 [`ClientHints`] 执行识别，结果经有界 LRU 缓存加速。
    pub fn detect(&self, user_agent: &str, hints: &ClientHints) -> DeviceInfo {
        let truncated_ua = truncate_bytes(user_agent, self.max_ua_bytes);
        let cache_enabled = self.cache.capacity() > 0;
        let cache_key = cache_enabled.then(|| CacheKey {
            user_agent: truncated_ua.to_owned(),
            hints: hints.cache_key(self.max_ua_bytes),
        });
        if let Some(key) = &cache_key {
            if let Some(cached) = self.cache.get(key) {
                metrics::record_cache_hit();
                metrics::record_lookup(cached.lookup_outcome());
                return cached;
            }
            metrics::record_cache_miss();
        }
        let rules = self.rules.load();
        let info = match_device(&rules, truncated_ua, hints, self.max_ua_bytes);
        if let Some(key) = cache_key {
            self.cache.insert(key, info.clone());
        }
        metrics::record_lookup(info.lookup_outcome());
        info
    }

    /// 从外部 Matomo 兼容 JSON 字节流重新编译并原子切换规则集，切换成功后清空旧缓存。
    pub fn reload_from_json(&self, bytes: &[u8]) -> Result<RuleReloadSummary, DeviceError> {
        let compiled =
            CompiledRuleSet::from_json_bytes(bytes, self.max_rules_bytes, self.builtin_fallback)
                .inspect_err(|_| {
                    metrics::record_rules_reload("invalid");
                })?;
        let summary = self.replace_rules(compiled);
        metrics::record_rules_reload("reloaded");
        Ok(summary)
    }

    /// 当前生效规则快照的版本号（内置默认规则为 `Some("builtin")`）。
    pub fn snapshot_version(&self) -> Option<String> {
        self.rules.load().version.clone()
    }

    /// 当前生效规则集包含的预编译正则总数。
    pub fn rule_count(&self) -> usize {
        self.rules.load().rule_count()
    }

    /// 单条 UA 截断上限（字节）。
    pub fn max_ua_bytes(&self) -> usize {
        self.max_ua_bytes
    }

    /// LRU 缓存最大容量。
    pub fn cache_capacity(&self) -> usize {
        self.cache.capacity()
    }

    /// LRU 缓存当前已缓存条目数。
    pub fn cache_len(&self) -> usize {
        self.cache.len()
    }

    /// 手动清空进程内 LRU 缓存。
    pub fn clear_cache(&self) {
        self.cache.clear();
    }

    pub(crate) fn replace_rules(&self, compiled: CompiledRuleSet) -> RuleReloadSummary {
        let summary = RuleReloadSummary {
            version: compiled.version.clone(),
            rule_count: compiled.rule_count(),
        };
        self.rules.store(Arc::new(compiled));
        self.cache.clear();
        summary
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client_meta::config::DEFAULT_MAX_RULES_BYTES;

    fn padded_rules_json(version: &str, target_len: usize) -> Vec<u8> {
        let head = format!(
            "{{\"version\":\"{version}\",\"bots\":[{{\"regex\":\"OversizedBot/\",\"name\":\"OversizedBot\"}}]}}"
        );
        assert!(target_len >= head.len());
        let mut bytes = Vec::with_capacity(target_len);
        bytes.extend_from_slice(head.as_bytes());
        bytes.resize(target_len, b' ');
        bytes
    }

    #[test]
    fn reload_from_json_honors_max_rules_bytes_above_default_and_rejects_overflow() {
        let configured_limit = DEFAULT_MAX_RULES_BYTES + 4_096;
        let mut config = DeviceConfig::default();
        config.update.max_rules_bytes = configured_limit;
        let detector = DeviceDetector::from_compiled(CompiledRuleSet::builtin(), &config);

        let allowed = padded_rules_json("large-v1", DEFAULT_MAX_RULES_BYTES + 128);
        let summary = detector.reload_from_json(&allowed).unwrap();
        assert_eq!(summary.version.as_deref(), Some("large-v1"));
        assert_eq!(detector.snapshot_version().as_deref(), Some("large-v1"));
        let bot = detector.detect_user_agent("OversizedBot/1.0");
        assert!(bot.is_bot);
        assert_eq!(bot.bot_name.as_deref(), Some("OversizedBot"));

        let oversized = padded_rules_json("too-large", configured_limit + 1);
        let err = detector.reload_from_json(&oversized).unwrap_err();
        assert!(matches!(err, DeviceError::InvalidRules(_)));
        assert_eq!(detector.snapshot_version().as_deref(), Some("large-v1"));
    }

    #[test]
    fn concurrent_detect_reads_cache_consistently_within_capacity() {
        let config = DeviceConfig {
            cache_capacity: 64,
            ..DeviceConfig::default()
        };
        let detector = Arc::new(DeviceDetector::from_compiled(
            CompiledRuleSet::builtin(),
            &config,
        ));
        let samples = [
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148",
                ClientHints::default(),
                Some("Apple"),
            ),
            (
                "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 Chrome/126.0.0.0 Mobile Safari/537.36",
                ClientHints::new().with_model("23116PN5BC"),
                Some("Xiaomi"),
            ),
            (
                "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 Chrome/126.0.0.0 Mobile Safari/537.36",
                ClientHints::new().with_model("ALN-AL00"),
                Some("Huawei"),
            ),
        ];

        std::thread::scope(|scope| {
            let samples = &samples;
            for worker in 0..8 {
                let detector = Arc::clone(&detector);
                scope.spawn(move || {
                    for round in 0..100 {
                        let (ua, hints, expected_brand) =
                            &samples[(worker + round) % samples.len()];
                        let info = detector.detect(ua, hints);
                        assert_eq!(info.brand.as_deref(), *expected_brand);
                    }
                });
            }
        });

        assert_eq!(detector.cache_len(), samples.len());
        assert!(detector.cache_len() <= detector.cache_capacity());
        detector.clear_cache();
        assert_eq!(detector.cache_len(), 0);
    }
}
