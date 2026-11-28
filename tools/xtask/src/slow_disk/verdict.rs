use crate::support::idempotent::{classify, Submitted};
use anyhow::{bail, ensure, Result};
use serde_json::Value;
use std::time::Duration;

/// 冻结期间一次提交的合格结局。
#[derive(Debug, PartialEq, Eq)]
pub enum Frozen {
    /// 503：确定没有写入，解冻后同键换内容重提必须被接纳。
    Rejected,
    /// 504 `task_commit_unknown`：解冻后同键原样重提对账。
    Unconfirmed(String),
}

/// 冻结期间写入阻塞，提交只能在 `bound` 内以 503 或 504 结束；200 说明写入没有被冻结，场景本身无效。
pub fn frozen_submit(
    status: Option<u16>,
    elapsed: Duration,
    body: &Value,
    bound: Duration,
) -> Result<Frozen> {
    let frozen = match classify(status, body) {
        Submitted::Unavailable => Frozen::Rejected,
        Submitted::CommitUnknown(candidate) => Frozen::Unconfirmed(candidate),
        Submitted::Accepted(id) => {
            bail!("submit was accepted as {id} while the Task volume was frozen")
        }
        Submitted::Unreachable => bail!(
            "submit got no response within {}ms while frozen: {body}",
            elapsed.as_millis()
        ),
        Submitted::Other => bail!("frozen submit returned {status:?} {body}"),
    };
    ensure!(
        elapsed <= bound,
        "frozen submit ended after {}ms, over the {}ms admission bound",
        elapsed.as_millis(),
        bound.as_millis()
    );
    Ok(frozen)
}

/// 慢盘不能让 Fabric 误判 peer 死亡：每个进程看到的存活成员数保持为 N。
pub fn live_nodes_held(node: usize, observed: f64, expected: usize) -> Result<()> {
    ensure!(
        observed == expected as f64,
        "node {node} saw kxed_fabric_live_nodes={observed} while the disk was frozen, expected {expected}"
    );
    Ok(())
}

pub fn healthy(node: usize, status: Option<u16>) -> Result<()> {
    ensure!(
        status == Some(200),
        "node {node} /healthz returned {status:?} while the disk was frozen"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const BOUND: Duration = Duration::from_secs(3);

    #[test]
    fn a_bounded_503_or_504_is_the_only_frozen_outcome() {
        let fast = Duration::from_millis(1_100);
        assert_eq!(
            frozen_submit(Some(503), fast, &json!("busy"), BOUND).unwrap(),
            Frozen::Rejected
        );
        let unknown = json!({"error": "task_commit_unknown", "task_id": "c"});
        assert_eq!(
            frozen_submit(Some(504), fast, &unknown, BOUND).unwrap(),
            Frozen::Unconfirmed("c".into())
        );
        let slow = frozen_submit(Some(503), Duration::from_secs(4), &json!("busy"), BOUND);
        assert!(slow.unwrap_err().to_string().contains("admission bound"));
        let accepted = frozen_submit(Some(200), fast, &json!({"id": "a"}), BOUND);
        assert!(accepted.unwrap_err().to_string().contains("accepted"));
        assert!(frozen_submit(None, BOUND, &Value::Null, BOUND).is_err());
        assert!(frozen_submit(Some(500), fast, &json!("boom"), BOUND).is_err());
        assert!(frozen_submit(Some(504), fast, &json!("gateway"), BOUND).is_err());
    }

    #[test]
    fn membership_and_liveness_must_hold_on_every_node() {
        live_nodes_held(0, 3.0, 3).unwrap();
        let shrunk = live_nodes_held(1, 2.0, 3).unwrap_err();
        assert!(shrunk.to_string().contains("node 1"));
        healthy(0, Some(200)).unwrap();
        assert!(healthy(2, Some(503)).is_err());
        assert!(healthy(2, None).is_err());
    }
}
