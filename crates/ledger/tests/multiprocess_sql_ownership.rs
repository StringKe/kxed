use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use kxed_core::testing::PluginHarness;
use kxed_ledger::{
    Account, AccountFlags, AppCtxLedger, CreateAccountResult, LedgerBackendKind, LedgerConfig,
    LedgerError, LedgerOwnership, LedgerPlacement, LedgerPlugin,
};
use kxed_plugins::seaorm::SeaOrmPlugin;
use tempfile::TempDir;

const ENV_DB_URL: &str = "KXED_TEST_LEDGER_CHILD_DB_URL";
const ENV_GROUP: &str = "KXED_TEST_LEDGER_CHILD_GROUP";
const ENV_INITIAL_FENCE: &str = "KXED_TEST_LEDGER_CHILD_FENCE";
const LEDGER_USD: u32 = 1;
const GROUP_ID: &str = "shared-sql-wallet";

/// 测试用固定/可切换归属器：非 0 表示以对应 `fence` 持有分片，0 表示 `Foreign`。
/// 仅用于隔离验证，不包含自动选主能力，不可直接用于生产选主。
struct SwitchableFencePlacement {
    fence: AtomicU64,
}

impl SwitchableFencePlacement {
    fn new(initial_fence: u64) -> Self {
        Self {
            fence: AtomicU64::new(initial_fence),
        }
    }

    fn set(&self, fence: u64) {
        self.fence.store(fence, Ordering::Release);
    }
}

impl LedgerPlacement for SwitchableFencePlacement {
    fn ownership(&self, _group_id: &str) -> LedgerOwnership {
        match self.fence.load(Ordering::Acquire) {
            0 => LedgerOwnership::Foreign,
            fence => LedgerOwnership::Owned { fence },
        }
    }
}

#[tokio::test]
#[ignore = "child process entrypoint for ledger_multiprocess_sql_ownership"]
async fn mp_worker_entrypoint() {
    let db_url = std::env::var(ENV_DB_URL).expect("KXED_TEST_LEDGER_CHILD_DB_URL");
    let group = std::env::var(ENV_GROUP).expect("KXED_TEST_LEDGER_CHILD_GROUP");
    let initial_fence: u64 = std::env::var(ENV_INITIAL_FENCE)
        .expect("KXED_TEST_LEDGER_CHILD_FENCE")
        .parse()
        .expect("valid fence u64");

    let placement = Arc::new(SwitchableFencePlacement::new(initial_fence));
    let mut cfg = LedgerConfig::default();
    cfg.backend = LedgerBackendKind::Sql;
    cfg.batch_wait = std::time::Duration::from_millis(1);

    let mut harness = PluginHarness::new()
        .config_override("database.url", db_url)
        .config(cfg)
        .plugin(SeaOrmPlugin::new())
        .plugin(
            LedgerPlugin::new().with_placement(Arc::clone(&placement) as Arc<dyn LedgerPlacement>),
        )
        .boot()
        .await
        .expect("boot child sql ledger harness");

    let service = harness.app().ledger().expect("ledger service");
    println!("READY pid={}", std::process::id());
    std::io::stdout().flush().expect("flush ready");

    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let line = line.expect("read command line");
        let cmd = line.trim();
        if cmd == "quit" {
            break;
        }
        let response = match cmd.split_once(' ') {
            Some(("write", id_str)) => {
                let id: u128 = id_str.parse().expect("account id");
                match service
                    .create_accounts(
                        &group,
                        vec![Account::new(id, LEDGER_USD, 100, AccountFlags::NONE)],
                    )
                    .await
                {
                    Ok(res) if res == vec![CreateAccountResult::Ok] => "OK".to_owned(),
                    Ok(other) => format!("OTHER {other:?}"),
                    Err(err) => format_err(&err),
                }
            }
            Some(("read", id_str)) => {
                let id: u128 = id_str.parse().expect("account id");
                match service.account(&group, id).await {
                    Ok(Some(_)) => "SOME".to_owned(),
                    Ok(None) => "NONE".to_owned(),
                    Err(err) => format_err(&err),
                }
            }
            Some(("events", after_str)) => {
                let after: u64 = after_str.parse().expect("after_seq");
                match service.events_since(&group, after, 100).await {
                    Ok(events) => {
                        let last_seq = events.last().map_or(0, |ev| ev.commit_seq);
                        format!("EVENTS count={} last_seq={last_seq}", events.len())
                    }
                    Err(err) => format_err(&err),
                }
            }
            Some(("set_fence", fence_str)) => {
                let next: u64 = fence_str.parse().expect("next fence");
                placement.set(next);
                format!("FENCE {next}")
            }
            None if cmd == "tb" => match service.trial_balance(&group, LEDGER_USD).await {
                Ok(tb) => format!("TB balanced={}", tb.balanced),
                Err(err) => format_err(&err),
            },
            None if cmd == "set_foreign" => {
                placement.set(0);
                "FOREIGN".to_owned()
            }
            other => panic!("unexpected worker command: {other:?}"),
        };
        println!("OBS {response}");
        std::io::stdout().flush().expect("flush obs");
    }

    harness.shutdown().await.expect("shutdown child harness");
}

fn format_err(err: &LedgerError) -> String {
    match err {
        LedgerError::ForeignGroup { .. } => "ERR_FOREIGN".to_owned(),
        LedgerError::FenceStale {
            expected, actual, ..
        } => {
            format!("ERR_FENCE_STALE expected={expected} actual={actual}")
        }
        LedgerError::PlacementUnavailable { .. } => "ERR_UNAVAILABLE".to_owned(),
        other => format!("ERR_OTHER {other}"),
    }
}

struct WorkerProcess {
    name: &'static str,
    pid: u32,
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl WorkerProcess {
    fn spawn(name: &'static str, db_url: &str, group: &str, initial_fence: u64) -> Self {
        let mut child = Command::new(std::env::current_exe().expect("current_exe"))
            .args([
                "--exact",
                "mp_worker_entrypoint",
                "--ignored",
                "--nocapture",
            ])
            .env(ENV_DB_URL, db_url)
            .env(ENV_GROUP, group)
            .env(ENV_INITIAL_FENCE, initial_fence.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn worker process");

        let stdin = child.stdin.take().expect("child stdin");
        let mut stdout = BufReader::new(child.stdout.take().expect("child stdout"));

        let mut line = String::new();
        let pid = loop {
            line.clear();
            let n = stdout.read_line(&mut line).expect("read READY line");
            assert!(n > 0, "worker {name} exited before READY");
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("READY pid=") {
                break rest.parse::<u32>().expect("parse worker pid");
            }
        };

        Self {
            name,
            pid,
            child,
            stdin,
            stdout,
        }
    }

    fn cmd(&mut self, command: &str) -> String {
        writeln!(self.stdin, "{command}").expect("write worker cmd");
        self.stdin.flush().expect("flush worker cmd");

        let mut line = String::new();
        loop {
            line.clear();
            let n = self.stdout.read_line(&mut line).expect("read OBS line");
            assert!(
                n > 0,
                "worker {} exited before responding to `{command}`",
                self.name
            );
            let trimmed = line.trim();
            if let Some(obs) = trimmed.strip_prefix("OBS ") {
                return obs.to_owned();
            }
        }
    }

    fn quit(mut self) {
        let _ = writeln!(self.stdin, "quit");
        let _ = self.stdin.flush();
        let status = self.child.wait().expect("wait child exit");
        assert!(
            status.success(),
            "worker {} exited abnormally: {status}",
            self.name
        );
    }
}

impl Drop for WorkerProcess {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[test]
fn three_processes_single_owner_safe_handover_and_no_fence_reuse() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("shared_ledger.sqlite");
    let db_url = format!("sqlite://{}?mode=rwc", db_path.display());

    // 阶段 1：三份独立 OS 进程共享同一 SQL 数据库，仅 A 为唯一所有者（fence=1001），B/C 为 Foreign。
    let mut proc_a = WorkerProcess::spawn("A", &db_url, GROUP_ID, 1001);
    let mut proc_b = WorkerProcess::spawn("B", &db_url, GROUP_ID, 0);
    let mut proc_c = WorkerProcess::spawn("C", &db_url, GROUP_ID, 0);

    let pids: HashSet<u32> = [proc_a.pid, proc_b.pid, proc_c.pid].into_iter().collect();
    assert_eq!(pids.len(), 3, "three workers must be distinct OS processes");

    assert_eq!(proc_a.cmd("write 11"), "OK");
    assert_eq!(proc_a.cmd("write 12"), "OK");

    // 非所有者 B 通过只读事件流 events_since 对账，不触发 claim_group，不影响 A 继续写。
    assert_eq!(proc_b.cmd("events 0"), "EVENTS count=2 last_seq=2");
    assert_eq!(proc_a.cmd("write 13"), "OK");

    // 非所有者 B/C 的账户读取、试算平衡与写入均被明确拒绝（ForeignGroup），业务层据此路由到所有者。
    assert_eq!(proc_b.cmd("read 11"), "ERR_FOREIGN");
    assert_eq!(proc_b.cmd("tb"), "ERR_FOREIGN");
    assert_eq!(proc_b.cmd("write 22"), "ERR_FOREIGN");
    assert_eq!(proc_c.cmd("read 11"), "ERR_FOREIGN");
    assert_eq!(proc_c.cmd("write 33"), "ERR_FOREIGN");

    // 唯一所有者 A 在 B/C 多次读/写尝试后仍可持续写入。
    assert_eq!(proc_a.cmd("write 14"), "OK");
    assert_eq!(proc_a.cmd("write 15"), "OK");
    assert_eq!(proc_a.cmd("write 16"), "OK");
    assert_eq!(proc_a.cmd("events 0"), "EVENTS count=6 last_seq=6");

    // 阶段 2：安全交接（A -> D）：撤销 A 写权 -> 优雅停机排空 -> 新所有者 D 以更高代次 1002 接手。
    assert_eq!(proc_a.cmd("set_foreign"), "FOREIGN");
    assert_eq!(proc_a.cmd("write 17"), "ERR_FOREIGN");
    proc_c.quit();
    proc_b.quit();
    proc_a.quit();

    let mut proc_d = WorkerProcess::spawn("D", &db_url, GROUP_ID, 1002);
    for id in 11..=16 {
        assert_eq!(proc_d.cmd(&format!("read {id}")), "SOME");
    }
    for rejected_id in [17, 22, 33] {
        assert_eq!(proc_d.cmd(&format!("read {rejected_id}")), "NONE");
    }
    assert_eq!(proc_d.cmd("events 0"), "EVENTS count=6 last_seq=6");
    assert_eq!(proc_d.cmd("write 44"), "OK");

    // 阶段 3：旧代次不被重用 —— 延迟恢复的旧进程持旧 fence=1001 读/写均报 FenceStale，不干扰 D。
    let mut proc_stale = WorkerProcess::spawn("A_stale", &db_url, GROUP_ID, 1001);
    assert_eq!(
        proc_stale.cmd("read 11"),
        "ERR_FENCE_STALE expected=1002 actual=1001"
    );
    assert_eq!(
        proc_stale.cmd("write 55"),
        "ERR_FENCE_STALE expected=1002 actual=1001"
    );
    proc_stale.quit();

    // D 仍保有写权并可继续提交。
    assert_eq!(proc_d.cmd("write 45"), "OK");
    assert_eq!(proc_d.cmd("events 0"), "EVENTS count=8 last_seq=8");

    // 回退到原节点同样必须先停旧写者，再分配严格更高的代次 1003（不能复用 1001）。
    assert_eq!(proc_d.cmd("set_foreign"), "FOREIGN");
    proc_d.quit();

    let mut proc_return = WorkerProcess::spawn("A_return", &db_url, GROUP_ID, 1003);
    assert_eq!(proc_return.cmd("read 45"), "SOME");
    assert_eq!(proc_return.cmd("read 55"), "NONE");
    assert_eq!(proc_return.cmd("events 0"), "EVENTS count=8 last_seq=8");
    assert_eq!(proc_return.cmd("write 46"), "OK");
    assert_eq!(proc_return.cmd("events 0"), "EVENTS count=9 last_seq=9");
    proc_return.quit();
}
