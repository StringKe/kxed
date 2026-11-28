//! 三个真实进程共用一个 SQLite 文件：owner 被 SIGSTOP 或 SIGKILL 后由存活进程接管，计数从存储延续；
//! 冻结的进程 SIGCONT 后收掉残留实例，全部进程退出后新一代进程从文件读回计数。
#![cfg(unix)]

mod node;
mod overflow;

use node::{until, Cluster, Node};

const COUNTER: &str = "/counters/visits";

/// 计数账本。502 与 504 的调用可能已经写入，下一次成功的取值允许多出这些次数，此外不能跳号也不能回退。
#[derive(Default)]
struct Ledger {
    value: i64,
    unknown: i64,
}

impl Ledger {
    fn increment(&mut self, node: &Node) -> i64 {
        until("an increment succeeds", || {
            let (status, body) = node.request("POST", COUNTER).expect("POST the counter");
            match status {
                200 => {
                    let value: i64 = body.trim().parse().expect("counter value");
                    let expected = self.value + 1..=self.value + 1 + self.unknown;
                    assert!(expected.contains(&value), "{value} is outside {expected:?}");
                    self.value = value;
                    self.unknown = 0;
                    Some(value)
                }
                502 | 504 => {
                    self.unknown += 1;
                    None
                }
                409 | 503 => None,
                other => panic!("POST {COUNTER} answered {other}: {body}"),
            }
        })
    }

    /// 读取经 owner 的缓存应答；刚接管的 owner 从存储重建，取值必须等于账本。
    fn read(&self, node: &Node) {
        let value = until("a read succeeds", || {
            let (status, body) = node.request("GET", COUNTER).expect("GET the counter");
            (status == 200).then(|| body.trim().parse::<i64>().expect("counter value"))
        });
        assert_eq!(value, self.value);
    }
}

fn warm(cluster: &Cluster, ledger: &mut Ledger) -> usize {
    for node in &cluster.nodes {
        ledger.increment(node);
    }
    assert_eq!(ledger.value, 3);
    cluster.owner_among(&[0, 1, 2])
}

#[test]
fn a_frozen_owner_is_replaced_and_gives_up_its_instance_after_resuming() {
    let directory = tempfile::tempdir().expect("tempdir");
    let cluster = Cluster::start(directory.path(), "freeze", 3);
    let mut ledger = Ledger::default();
    let owner = warm(&cluster, &mut ledger);
    let others: Vec<usize> = (0..3).filter(|index| *index != owner).collect();

    cluster.nodes[owner].freeze();
    for turn in 0..4 {
        ledger.increment(&cluster.nodes[others[turn % 2]]);
    }
    let successor = cluster.owner_among(&others);
    assert_ne!(cluster.nodes[successor].pid(), cluster.nodes[owner].pid());

    cluster.nodes[owner].resume();
    until("the resumed process gives up its stale instance", || {
        ledger.increment(&cluster.nodes[owner]);
        let active: Option<u64> = cluster.nodes.iter().map(Node::instances).sum();
        (active? == 1).then_some(())
    });
    for node in &cluster.nodes {
        ledger.increment(node);
        ledger.read(node);
    }
    cluster.owner_among(&[0, 1, 2]);
}

#[test]
fn a_killed_owner_is_replaced_and_a_new_cluster_resumes_the_stored_count() {
    let directory = tempfile::tempdir().expect("tempdir");
    let mut cluster = Cluster::start(directory.path(), "kill", 3);
    let mut ledger = Ledger::default();
    let owner = warm(&cluster, &mut ledger);

    let killed = cluster.nodes.remove(owner);
    let killed_pid = killed.pid();
    drop(killed);
    for turn in 0..4 {
        ledger.increment(&cluster.nodes[turn % 2]);
    }
    let successor = cluster.owner_among(&[0, 1]);
    assert_ne!(cluster.nodes[successor].pid(), killed_pid);
    for node in &cluster.nodes {
        ledger.read(node);
    }

    drop(cluster);
    let restarted = Cluster::start(directory.path(), "restart", 2);
    for node in &restarted.nodes {
        ledger.read(node);
    }
    ledger.increment(&restarted.nodes[0]);
    ledger.read(&restarted.nodes[1]);
}
