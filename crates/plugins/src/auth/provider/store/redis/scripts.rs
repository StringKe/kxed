use super::unavailable;
use crate::auth::provider::OAuthProviderError;
use crate::redis::fred::prelude::{ClientLike, Expiration, KeysInterface};
use crate::redis::fred::util::redis_keyslot;
use crate::redis::script::LuaScript;
use std::collections::BTreeMap;

/// 原子 CAS 替换：仅当 `KEYS[1]` 当前值等于 `ARGV[1]` 时覆写为 `ARGV[2]` 并刷新 TTL（秒）。
static CAS_REPLACE_SCRIPT: LuaScript = LuaScript::from_source(
    r#"if redis.call("GET", KEYS[1]) == ARGV[1] then redis.call("SET", KEYS[1], ARGV[2], "EX", tonumber(ARGV[3])) return 1 end return 0"#,
);

pub(super) fn key_slot(key: &str) -> u16 {
    redis_keyslot(key.as_bytes())
}

pub(super) fn group_keys_by_slot<K: AsRef<str>>(keys: &[K]) -> BTreeMap<u16, Vec<usize>> {
    let mut by_slot: BTreeMap<u16, Vec<usize>> = BTreeMap::new();
    for (idx, key) in keys.iter().enumerate() {
        by_slot.entry(key_slot(key.as_ref())).or_default().push(idx);
    }
    by_slot
}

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

    pub(super) async fn mget_raw(
        &self,
        keys: &[String],
    ) -> Result<Vec<Option<String>>, OAuthProviderError> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        if !self.pool.is_clustered() || keys.len() == 1 {
            return self.pool.mget(keys.to_vec()).await.map_err(unavailable);
        }
        let groups = group_keys_by_slot(keys);
        if groups.len() == 1 {
            return self.pool.mget(keys.to_vec()).await.map_err(unavailable);
        }
        let mut join_set = tokio::task::JoinSet::new();
        for indices in groups.into_values() {
            let slot_keys: Vec<String> = indices.iter().map(|&i| keys[i].clone()).collect();
            let pool = self.pool.clone();
            join_set.spawn(async move {
                let values: Vec<Option<String>> =
                    pool.mget(slot_keys).await.map_err(unavailable)?;
                Ok::<_, OAuthProviderError>((indices, values))
            });
        }
        let mut out = vec![None; keys.len()];
        while let Some(res) = join_set.join_next().await {
            let (indices, values) =
                res.map_err(|err| OAuthProviderError::storage_unavailable(err.to_string()))??;
            for (idx, val) in indices.into_iter().zip(values) {
                out[idx] = val;
            }
        }
        Ok(out)
    }

    pub(super) async fn mget_json<T: serde::de::DeserializeOwned>(
        &self,
        keys: &[String],
    ) -> Result<Vec<Option<(String, T)>>, OAuthProviderError> {
        let raws = self.mget_raw(keys).await?;
        let mut out = Vec::with_capacity(raws.len());
        for raw_opt in raws {
            match raw_opt {
                None => out.push(None),
                Some(raw) => {
                    let value = serde_json::from_str(&raw)
                        .map_err(|err| OAuthProviderError::storage_unavailable(err.to_string()))?;
                    out.push(Some((raw, value)));
                }
            }
        }
        Ok(out)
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
        let updated = CAS_REPLACE_SCRIPT
            .run(
                &self.pool,
                key.to_owned(),
                vec![
                    expected.to_owned(),
                    replacement.to_owned(),
                    ttl_secs.max(1).to_string(),
                ],
            )
            .await
            .map_err(unavailable)?;
        Ok(updated == 1)
    }
}
