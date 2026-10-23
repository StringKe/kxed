use super::{RedisTaskStore, TaskStoreError};
use fred::interfaces::LuaInterface;
use fred::types::Value;
use std::sync::atomic::Ordering;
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

/// 每个脚本把回复包成 `{nonce, reply}`：回复错位时客户端拿到的 nonce 不是本次调用的，不会把别的调用的 nil 当成结论。
/// common 与操作体一起放进 `__main`，操作体顶层的 `return` 因此只结束 `__main`。
macro_rules! enveloped {
    ($body:expr) => {
        Script::new(concat!(
            "local request = cjson.decode(ARGV[2])\nlocal function __main()\n",
            include_str!("scripts/common.lua"),
            "\n",
            $body,
            "\nend\nreturn {request.nonce, __main()}"
        ))
    };
}

pub(super) static TASKS: Script = enveloped!(include_str!("scripts/tasks.lua"));
pub(super) static CLAIM: Script = enveloped!(include_str!("scripts/claim.lua"));
pub(super) static GRAPH: Script = enveloped!(include_str!("scripts/graph.lua"));
pub(super) static CRON: Script = enveloped!(include_str!("scripts/cron.lua"));
pub(super) static PRUNE: Script = enveloped!(include_str!("scripts/prune.lua"));
pub(super) static DEAD: Script = enveloped!(include_str!("scripts/dead.lua"));
pub(super) static CONTROL: Script = enveloped!(include_str!("scripts/control.lua"));
pub(super) static CLOCK: Script = enveloped!("return now");

/// xtask db-outage 按这条字面量统计回复错位，改动时同步 `tools/xtask/src/db_outage/observe.rs`。
pub(super) const REPLY_MISMATCH: &str = "Redis reply does not belong to this call";

impl RedisTaskStore {
    pub(super) async fn eval(
        &self,
        script: &Script,
        operation: &str,
        mut request: serde_json::Value,
        bytes: &[bytes::Bytes],
    ) -> Result<Value, TaskStoreError> {
        let nonce = format!("{:x}", self.inner.nonce.fetch_add(1, Ordering::Relaxed));
        request["nonce"] = serde_json::Value::from(nonce.as_str());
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
        let reply = match client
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
                    .map_err(error)?
            }
            result => result.map_err(error)?,
        };
        opened(reply, &nonce).ok_or_else(|| {
            tracing::error!(operation, expected_nonce = nonce, "{REPLY_MISMATCH}");
            TaskStoreError::Unavailable
        })
    }
}

/// 脚本返回 nil 或 false 时封套只剩 nonce 一项，按 `Value::Null` 交给调用方。
fn opened(reply: Value, nonce: &str) -> Option<Value> {
    let Value::Array(mut items) = reply else {
        return None;
    };
    if items.len() > 2 || items.first().and_then(Value::as_str).as_deref() != Some(nonce) {
        return None;
    }
    Some(if items.len() == 2 {
        items.pop().unwrap_or(Value::Null)
    } else {
        Value::Null
    })
}

/// BUSY 不执行命令，OOM 只拦脚本的第一条写命令，两者都是确定未写入的 `Overloaded`。
/// LOADING 会让 Fred 断开连接并把同一错误复制给这条连接上全部在途命令，其中可能有已执行的，只能按结论未知处理。
pub(super) fn error(error: fred::error::Error) -> TaskStoreError {
    let details = error.details();
    if ["BUSY ", "OOM "]
        .iter()
        .any(|prefix| details.starts_with(prefix))
    {
        TaskStoreError::Overloaded
    } else if details.contains("KXED_CONFLICT") {
        TaskStoreError::IdempotencyConflict
    } else if details.contains("KXED_INVALID") {
        TaskStoreError::InvalidRecord
    } else if details.contains("KXED_CORRUPT") || details.starts_with("WRONGTYPE") {
        TaskStoreError::CorruptRecord
    } else {
        crate::storage::backend::unavailable(error)
    }
}

#[cfg(test)]
mod tests {
    use super::{error, TaskStoreError};
    use crate::TaskId;
    use fred::error::{Error, ErrorKind};

    fn classified(reply: &'static str) -> TaskStoreError {
        error(Error::new(ErrorKind::Unknown, reply))
    }

    #[test]
    fn busy_and_oom_are_overloaded_but_loading_is_unknown_for_admissions() {
        let busy = "BUSY Redis is busy running a script. You can only call SCRIPT KILL or SHUTDOWN NOSAVE.";
        let oom = "OOM command not allowed when used memory > 'maxmemory'.";
        assert_eq!(classified(busy), TaskStoreError::Overloaded);
        assert_eq!(classified(oom), TaskStoreError::Overloaded);
        let loading = classified("LOADING Redis is loading the dataset in memory");
        assert_eq!(loading, TaskStoreError::Unavailable);
        let id = TaskId::from_bytes([7; 16]);
        assert_eq!(
            super::super::commit(loading, id),
            TaskStoreError::CommitUnknown(id)
        );
    }
}
