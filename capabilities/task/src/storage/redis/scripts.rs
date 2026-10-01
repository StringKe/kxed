use super::{RedisTaskStore, TaskStoreError};
use fred::interfaces::LuaInterface;
use fred::types::Value;
use tokio::sync::OnceCell;

pub(super) struct Script {
    source: &'static str,
    hash: OnceCell<String>,
}

impl Script {
    const fn new(source: &'static str) -> Self {
        Self {
            source,
            hash: OnceCell::const_new(),
        }
    }
}

pub(super) static TASKS: Script = Script::new(concat!(
    include_str!("scripts/common.lua"),
    "\n",
    include_str!("scripts/tasks.lua")
));
pub(super) static CLAIM: Script = Script::new(concat!(
    include_str!("scripts/common.lua"),
    "\n",
    include_str!("scripts/claim.lua")
));
pub(super) static GRAPH: Script = Script::new(concat!(
    include_str!("scripts/common.lua"),
    "\n",
    include_str!("scripts/graph.lua")
));
pub(super) static CRON: Script = Script::new(concat!(
    include_str!("scripts/common.lua"),
    "\n",
    include_str!("scripts/cron.lua")
));
pub(super) static PRUNE: Script = Script::new(concat!(
    include_str!("scripts/common.lua"),
    "\n",
    include_str!("scripts/prune.lua")
));
pub(super) static CLOCK: Script =
    Script::new(concat!(include_str!("scripts/common.lua"), "\nreturn now"));

impl RedisTaskStore {
    pub(super) async fn eval(
        &self,
        script: &Script,
        operation: &str,
        request: serde_json::Value,
        bytes: &[bytes::Bytes],
    ) -> Result<Value, TaskStoreError> {
        // 未连接的客户端只会把命令排进重连队列，先选已连接的；全部断开时才排队，等调用方期限决定去留。
        let client = self.inner.pool.next_connected();
        let hash = script
            .hash
            .get_or_try_init(|| client.script_load::<String, _>(script.source))
            .await
            .map_err(error)?;
        let keys = vec![self.inner.base.clone()];
        let mut args = vec![
            Value::from(operation.to_owned()),
            Value::from(request.to_string()),
        ];
        args.extend(bytes.iter().cloned().map(Value::from));
        match client
            .evalsha(hash.clone(), keys.clone(), args.clone())
            .await
        {
            // NOSCRIPT 明确证明脚本尚未执行，只有这个错误允许透明重发。
            Err(failure) if failure.details().starts_with("NOSCRIPT") => {
                let loaded: String = client.script_load(script.source).await.map_err(error)?;
                if &loaded != hash {
                    return Err(TaskStoreError::CorruptRecord);
                }
                client
                    .evalsha(hash.clone(), keys, args)
                    .await
                    .map_err(error)
            }
            result => result.map_err(error),
        }
    }

    /// 按 id 读取的脚本回显请求 id：裸 nil 或别的 id 说明这条回复不属于本次读取，不能当作记录不存在。
    pub(super) async fn read(
        &self,
        script: &Script,
        operation: &str,
        id: String,
    ) -> Result<Value, TaskStoreError> {
        let value = self
            .eval(script, operation, serde_json::json!({"id": id}), &[])
            .await?;
        match value.convert::<(String, Value)>() {
            Ok((echoed, reply)) if echoed == id => Ok(reply),
            _ => {
                tracing::error!(id, operation, "Redis reply does not belong to this read");
                Err(TaskStoreError::Unavailable)
            }
        }
    }
}

pub(super) fn error(error: fred::error::Error) -> TaskStoreError {
    let details = error.details();
    if details.contains("KXED_CONFLICT") {
        TaskStoreError::IdempotencyConflict
    } else if details.contains("KXED_INVALID") {
        TaskStoreError::InvalidRecord
    } else if details.contains("KXED_CORRUPT") || details.starts_with("WRONGTYPE") {
        TaskStoreError::CorruptRecord
    } else {
        crate::storage::backend::unavailable(error)
    }
}
