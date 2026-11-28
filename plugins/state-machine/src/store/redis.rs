use crate::store::{
    CommitRequest, CommitResult, CreateResult, HistoryQuery, MachineRecord, StateMachineStore,
    StoreError, StoreFuture, TransitionRecord,
};
use kxed_plugin_redis::fred::prelude::{
    ClientLike, HashesInterface, KeysInterface, ListInterface, SetOptions,
};
use kxed_plugin_redis::fred::types::{ClusterHash, CustomCommand};
use kxed_plugin_redis::RedisPool;

const CAS_SCRIPT: &str = r#"
local inst_key = KEYS[1]
local hist_key = KEYS[2]
local idem_key = KEYS[3]
local expected_ver = tonumber(ARGV[1])
local next_json = ARGV[2]
local trans_json = ARGV[3]
local max_hist = tonumber(ARGV[4])
local idem_field = ARGV[5]

if idem_field ~= "" then
    local existing = redis.call("HGET", idem_key, idem_field)
    if existing then
        return {"REPLAY", existing}
    end
end

local current_raw = redis.call("GET", inst_key)
if not current_raw then
    return {"NOT_FOUND"}
end

local current = cjson.decode(current_raw)
if tonumber(current["version"]) ~= expected_ver then
    return {"CONFLICT", tostring(current["version"])}
end

redis.call("SET", inst_key, next_json)
redis.call("LPUSH", hist_key, trans_json)
redis.call("LTRIM", hist_key, 0, max_hist - 1)
if idem_field ~= "" then
    redis.call("HSET", idem_key, idem_field, trans_json)
end
return {"OK"}
"#;

/// 基于 [`RedisPool`] 的状态机存储适配器；通过同 slot hash tag 与 Lua 脚本保证原子 CAS 与幂等。
#[derive(Clone, Debug)]
pub struct RedisStateMachineStore {
    pool: RedisPool,
    key_prefix: String,
    max_history_per_entity: usize,
}

impl RedisStateMachineStore {
    /// 使用给定 [`RedisPool`]、键前缀与单实体历史上限构造 Redis 适配器。
    pub fn new(pool: RedisPool, key_prefix: impl Into<String>, max_history_per_entity: usize) -> Self {
        Self {
            pool,
            key_prefix: key_prefix.into(),
            max_history_per_entity: max_history_per_entity.max(1),
        }
    }

    /// 构造带 hash tag 的键名，保证同实例的快照、历史与幂等表落在同一 Cluster slot。
    fn keys(&self, machine: &str, entity_id: &str) -> (String, String, String) {
        let base = format!("{}:{{{machine}:{entity_id}}}", self.key_prefix);
        (
            format!("{base}:inst"),
            format!("{base}:hist"),
            format!("{base}:idem"),
        )
    }

    async fn eval_cas(&self, request: &CommitRequest) -> Result<CommitResult, StoreError> {
        let (inst_key, hist_key, idem_key) = self.keys(
            &request.next_record.machine,
            &request.next_record.entity_id,
        );
        let next_json = serde_json::to_string(&request.next_record)
            .map_err(|error| StoreError::Corrupted(error.to_string()))?;
        let trans_json = serde_json::to_string(&request.transition)
            .map_err(|error| StoreError::Corrupted(error.to_string()))?;
        let idem_field = request
            .transition
            .idempotency_key
            .clone()
            .unwrap_or_default();
        let command = CustomCommand::new_static("EVAL", ClusterHash::Offset(2), false);
        let args = vec![
            CAS_SCRIPT.to_owned(),
            "3".to_owned(),
            inst_key,
            hist_key,
            idem_key,
            request.expected_version.to_string(),
            next_json,
            trans_json,
            self.max_history_per_entity.to_string(),
            idem_field,
        ];
        let reply: Vec<String> = self
            .pool
            .custom(command, args)
            .await
            .map_err(backend_error)?;
        match reply.first().map(String::as_str) {
            Some("OK") => Ok(CommitResult::Committed(request.next_record.clone())),
            Some("NOT_FOUND") => Ok(CommitResult::NotFound),
            Some("CONFLICT") => {
                let actual = reply
                    .get(1)
                    .and_then(|raw| raw.parse::<u64>().ok())
                    .ok_or_else(|| StoreError::Corrupted("invalid conflict version".to_owned()))?;
                Ok(CommitResult::VersionConflict { actual })
            }
            Some("REPLAY") => {
                let raw = reply
                    .get(1)
                    .ok_or_else(|| StoreError::Corrupted("missing replay payload".to_owned()))?;
                let record: TransitionRecord = serde_json::from_str(raw)
                    .map_err(|error| StoreError::Corrupted(error.to_string()))?;
                Ok(CommitResult::IdempotentReplay(record))
            }
            other => Err(StoreError::Corrupted(format!(
                "unexpected redis cas reply: {other:?}"
            ))),
        }
    }
}

impl StateMachineStore for RedisStateMachineStore {
    fn load<'a>(
        &'a self,
        machine: &'a str,
        entity_id: &'a str,
    ) -> StoreFuture<'a, Result<Option<MachineRecord>, StoreError>> {
        Box::pin(async move {
            let (inst_key, _, _) = self.keys(machine, entity_id);
            let raw: Option<String> = self.pool.get(inst_key).await.map_err(backend_error)?;
            let Some(raw) = raw else {
                return Ok(None);
            };
            let record = serde_json::from_str(&raw)
                .map_err(|error| StoreError::Corrupted(error.to_string()))?;
            Ok(Some(record))
        })
    }

    fn create_if_absent<'a>(
        &'a self,
        record: &'a MachineRecord,
    ) -> StoreFuture<'a, Result<CreateResult, StoreError>> {
        Box::pin(async move {
            let (inst_key, _, _) = self.keys(&record.machine, &record.entity_id);
            let payload = serde_json::to_string(record)
                .map_err(|error| StoreError::Corrupted(error.to_string()))?;
            let reply: Option<String> = self
                .pool
                .set(&inst_key, payload, None, Some(SetOptions::NX), false)
                .await
                .map_err(backend_error)?;
            if reply.is_some() {
                return Ok(CreateResult::Created(record.clone()));
            }
            let existing = self
                .load(&record.machine, &record.entity_id)
                .await?
                .ok_or_else(|| {
                    StoreError::Unavailable("instance disappeared during create_if_absent".to_owned())
                })?;
            Ok(CreateResult::AlreadyExists(existing))
        })
    }

    fn compare_and_swap<'a>(
        &'a self,
        request: &'a CommitRequest,
    ) -> StoreFuture<'a, Result<CommitResult, StoreError>> {
        Box::pin(async move { self.eval_cas(request).await })
    }

    fn history<'a>(
        &'a self,
        query: &'a HistoryQuery,
    ) -> StoreFuture<'a, Result<Vec<TransitionRecord>, StoreError>> {
        Box::pin(async move {
            let (_, hist_key, _) = self.keys(&query.machine, &query.entity_id);
            let upper = i64::try_from(self.max_history_per_entity).unwrap_or(1000) - 1;
            let raw_items: Vec<String> = self
                .pool
                .lrange(hist_key, 0, upper)
                .await
                .map_err(backend_error)?;
            let mut records = Vec::with_capacity(query.limit.min(raw_items.len()));
            for raw in raw_items {
                let entry: TransitionRecord = serde_json::from_str(&raw)
                    .map_err(|error| StoreError::Corrupted(error.to_string()))?;
                if query
                    .before_version
                    .is_some_and(|before| entry.version >= before)
                {
                    continue;
                }
                records.push(entry);
                if records.len() >= query.limit {
                    break;
                }
            }
            Ok(records)
        })
    }

    fn find_by_idempotency<'a>(
        &'a self,
        machine: &'a str,
        entity_id: &'a str,
        key: &'a str,
    ) -> StoreFuture<'a, Result<Option<TransitionRecord>, StoreError>> {
        Box::pin(async move {
            let (_, _, idem_key) = self.keys(machine, entity_id);
            let raw: Option<String> = self
                .pool
                .hget(idem_key, key)
                .await
                .map_err(backend_error)?;
            let Some(raw) = raw else {
                return Ok(None);
            };
            let record = serde_json::from_str(&raw)
                .map_err(|error| StoreError::Corrupted(error.to_string()))?;
            Ok(Some(record))
        })
    }
}

fn backend_error(error: impl std::fmt::Display) -> StoreError {
    tracing::debug!(error = %error, "state machine redis command failed");
    StoreError::Unavailable("redis backend command failed".to_owned())
}
