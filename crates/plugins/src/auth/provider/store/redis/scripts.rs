use super::unavailable;
use crate::auth::provider::OAuthProviderError;
use crate::redis::fred::prelude::{ClientLike, Expiration, KeysInterface};
use crate::redis::fred::types::{ClusterHash, CustomCommand};

/// 原子 CAS 替换：仅当 `KEYS[1]` 当前值等于 `ARGV[1]` 时覆写为 `ARGV[2]` 并刷新 TTL（秒）。
pub(super) const CAS_REPLACE_SCRIPT: &str = r#"if redis.call("GET", KEYS[1]) == ARGV[1] then redis.call("SET", KEYS[1], ARGV[2], "EX", tonumber(ARGV[3])) return 1 end return 0"#;

impl super::RedisOAuthProviderStore {
    pub(super) async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        key: &str,
    ) -> Result<Option<(String, T)>, OAuthProviderError> {
        let raw: Option<String> = self.pool.get(key).await.map_err(unavailable)?;
        let Some(raw) = raw else {
            return Ok(None);
        };
        let value = serde_json::from_str(&raw)
            .map_err(|err| OAuthProviderError::storage_unavailable(err.to_string()))?;
        Ok(Some((raw, value)))
    }

    pub(super) async fn set_json<T: serde::Serialize>(
        &self,
        key: &str,
        value: &T,
        ttl_secs: Option<i64>,
    ) -> Result<(), OAuthProviderError> {
        let raw = serde_json::to_string(value)
            .map_err(|err| OAuthProviderError::internal(err.to_string()))?;
        let exp = ttl_secs.map(|s| Expiration::EX(s.max(1)));
        let _: () = self
            .pool
            .set(key, raw, exp, None, false)
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    pub(super) async fn cas_replace(
        &self,
        key: &str,
        expected: &str,
        replacement: &str,
        ttl_secs: i64,
    ) -> Result<bool, OAuthProviderError> {
        let command = CustomCommand::new_static("EVAL", ClusterHash::Offset(2), false);
        let args = vec![
            CAS_REPLACE_SCRIPT.to_owned(),
            "1".to_owned(),
            key.to_owned(),
            expected.to_owned(),
            replacement.to_owned(),
            ttl_secs.max(1).to_string(),
        ];
        let updated: i64 = self.pool.custom(command, args).await.map_err(unavailable)?;
        Ok(updated == 1)
    }
}

pub(super) fn escape_segment(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '{' => out.push_str("%7B"),
            '}' => out.push_str("%7D"),
            other => out.push(other),
        }
    }
    out
}
