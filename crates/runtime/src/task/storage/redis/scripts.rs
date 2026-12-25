use super::{RedisTaskStore, TaskStoreError};
use crate::redis_script::LuaScript as Script;
use fred::interfaces::{ClientLike, ClusterInterface};
use fred::types::Value;
use std::sync::atomic::Ordering;

/// 将脚本操作体与公共辅助函数封装进 `__main` 并返回 `{nonce, reply}`，通过比对 nonce 拦截错位响应。
macro_rules! enveloped {
    ($body:expr) => {
        Script::from_source(concat!(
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
        let keys = vec![self.inner.base.clone()];
        let mut args = vec![
            Value::from(operation.to_owned()),
            Value::from(request.to_string()),
        ];
        args.extend(bytes.iter().cloned().map(Value::from));
        let reply: Value = match script.eval(client, keys, args).await {
            Ok(reply) => reply,
            Err(err) => {
                // Lua 脚本内部触发的 READONLY（形如 `ERR Error running script ... READONLY ...`）不会命中 Fred 的前缀重连规则，需主动触发重连/集群刷新以解析新主节点。
                if is_readonly_error(&err) {
                    if client.client_config().server.is_clustered() {
                        let _ =
                            tokio::time::timeout(self.inner.timeout, client.sync_cluster()).await;
                    } else {
                        let _ =
                            tokio::time::timeout(self.inner.timeout, client.force_reconnection())
                                .await;
                    }
                }
                return Err(error(err));
            }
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

pub(super) fn is_readonly_error(error: &fred::error::Error) -> bool {
    let details = error.details();
    details.starts_with("READONLY") || details.contains("READONLY ")
}

/// `BUSY` 与仅拦截首条写命令的 `OOM` 归类为确定未写入的 `Overloaded`；`LOADING` 会中断连接并广播给全部在途命令，按结论未知处理；`READONLY` 归类为可恢复 `Unavailable`。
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
        crate::task::storage::backend::unavailable(error)
    }
}

#[cfg(test)]
mod tests {
    use super::{TaskStoreError, error};
    use crate::task::TaskId;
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

    #[test]
    fn readonly_errors_are_detected_and_classified_as_recoverable_unavailable() {
        for reply in [
            "READONLY You can't write against a read only replica.",
            "ERR Error running script (call to f_0123): @user_script:12: -READONLY You can't write against a read only replica.",
        ] {
            let err = Error::new(ErrorKind::Unknown, reply);
            assert!(super::is_readonly_error(&err), "{reply}");
            let mapped = error(err);
            assert_eq!(mapped, TaskStoreError::Unavailable, "{reply}");
            assert!(mapped.is_transient(), "{reply}");
        }
        assert!(!super::is_readonly_error(&Error::new(
            ErrorKind::Unknown,
            "WRONGTYPE Operation against a key holding the wrong kind of value"
        )));
    }
}
