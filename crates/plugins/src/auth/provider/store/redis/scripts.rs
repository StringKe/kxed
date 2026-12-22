use super::unavailable;
use crate::auth::provider::OAuthProviderError;
use crate::redis::cluster::mget_values;
use crate::redis::fred::prelude::{Expiration, KeysInterface};
use crate::redis::script::LuaScript;

/// 原子 CAS 替换：仅当 `KEYS[1]` 当前值等于 `ARGV[1]` 时覆写为 `ARGV[2]` 并刷新 TTL（秒）。
static CAS_REPLACE_SCRIPT: LuaScript = LuaScript::from_source(
    r#"if redis.call("GET", KEYS[1]) == ARGV[1] then redis.call("SET", KEYS[1], ARGV[2], "EX", tonumber(ARGV[3])) return 1 end return 0"#,
);

/// 登出投递租约原子回写：`KEYS[1]` 为租约键、`KEYS[2]` 为任务键（同 `{logout:<jti>}` 槽位）；
/// 仅当租约仍归属 `ARGV[1]` 且任务存在时原子更新任务并删除租约，返回 `1`，否则放弃回写返回 `0`。
static UPDATE_LOGOUT_OWNED_SCRIPT: LuaScript = LuaScript::from_source(
    r#"if redis.call("GET", KEYS[1]) ~= ARGV[1] then return 0 end if redis.call("EXISTS", KEYS[2]) == 0 then redis.call("DEL", KEYS[1]) return 0 end redis.call("SET", KEYS[2], ARGV[2], "EX", tonumber(ARGV[3])) redis.call("DEL", KEYS[1]) return 1"#,
);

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
        mget_values(&self.pool, keys).await.map_err(unavailable)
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

    pub(super) async fn update_logout_if_owned(
        &self,
        lease_key: &str,
        job_key: &str,
        lease_owner: &str,
        replacement: &str,
        ttl_secs: i64,
    ) -> Result<bool, OAuthProviderError> {
        let updated: i64 = UPDATE_LOGOUT_OWNED_SCRIPT
            .eval(
                &self.pool,
                vec![lease_key.to_owned(), job_key.to_owned()],
                vec![
                    lease_owner.to_owned(),
                    replacement.to_owned(),
                    ttl_secs.max(1).to_string(),
                ],
            )
            .await
            .map_err(unavailable)?;
        Ok(updated == 1)
    }
}
