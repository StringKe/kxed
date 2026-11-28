use super::{LakeEngine, TextMatch, DEFAULT_LAKE_QUERY_TIMEOUT, MAX_LAKE_QUERY_TIMEOUT};
use crate::search::SearchError;
use kxed_core::{ConfigError, ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const MAX_URL_BYTES: usize = 8_192;

/// `search.lake` 配置段。`url` 非空时 plugin 额外发布只读的 `Search<LakeEngine>`，与主引擎并存。
#[derive(Deserialize)]
#[non_exhaustive]
pub struct LakeConfig {
    /// `lake://user:password@host:443/database?warehouse=name`，是 secret。
    pub url: SecretString,
    #[serde(with = "kxed_duration")]
    pub query_timeout: Duration,
    pub text_match: TextMatchSetting,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TextMatchSetting {
    InvertedIndex,
    Substring,
}

impl LakeConfig {
    pub fn defaults() -> Value {
        json!({
            "url": "",
            "query_timeout": crate::search::config::duration_text(DEFAULT_LAKE_QUERY_TIMEOUT),
            "text_match": "inverted_index"
        })
    }

    pub fn validate(&self, namespace: &'static str) -> Result<(), ConfigError> {
        ConfigError::ensure_duration_range(
            namespace,
            "lake.query_timeout",
            self.query_timeout,
            Duration::from_secs(1),
            MAX_LAKE_QUERY_TIMEOUT,
        )?;
        let url = self.url.expose_secret();
        if url.is_empty() {
            return Ok(());
        }
        let shaped = url.len() <= MAX_URL_BYTES
            && url.trim() == url
            && !url.bytes().any(|byte| byte < 0x20 || byte == 0x7f);
        if shaped && LakeEngine::new(url).is_ok() {
            Ok(())
        } else {
            Err(ConfigError::Section {
                namespace,
                message: "lake.url must be a lake:// connection string of at most 8192 bytes"
                    .to_owned(),
            })
        }
    }

    /// 为空时返回 `None`；只解析连接串，不建连。
    pub fn engine(&self) -> Result<Option<LakeEngine>, SearchError> {
        let url = self.url.expose_secret();
        if url.is_empty() {
            return Ok(None);
        }
        let text_match = match self.text_match {
            TextMatchSetting::InvertedIndex => TextMatch::InvertedIndex,
            TextMatchSetting::Substring => TextMatch::Substring,
        };
        let engine = LakeEngine::new(url)?
            .with_query_timeout(self.query_timeout)
            .with_text_match(text_match);
        Ok(Some(engine))
    }
}
