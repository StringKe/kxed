//! 真实进程 CLI 用例的共用部分：kxed-smoke 的声明（见 crates/smoke/README.md）、命令进程的执行与表格 JSON 读取。

use kxed::serde_json::{self, Value};
use kxed::testing::EVENT_LIMIT;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub const PROBE_ENV: &str = "SMOKE_PROBE";
pub const TASK: &str = "Settle";
pub const REFUND: &str = "Refund";
pub const CRON_NAME: &str = "smoke-new-year";
pub const EVENT: &str = "Settled";
pub const ROUTE_SETTLE: &str = "/smoke/settle/{order}";
pub const ROUTE_WS: &str = "/smoke/ws";
pub const ROUTE_PROBE: &str = "/smoke/probe";
pub const HOLD_MARKER: &str = "kxed-smoke: command holding";
/// `SMOKE_STALL=start|drain` 让 binary 的 `Stall` plugin 卡在对应 hook 并写出下面的标记。
pub const STALL_ENV: &str = "SMOKE_STALL";
/// 设置后 binary 注册 `SecurityPlugin`，用来验证官方 plugin 的配置判定。
pub const SECURITY_ENV: &str = "SMOKE_SECURITY";
pub const START_STALLED: &str = "kxed-smoke: start stalled";
pub const DRAIN_STALLED: &str = "kxed-smoke: drain stalled";
/// 启动档命令进程在 info 级别写出的启动日志。
pub const INFO_LINE: &str = "configuration loaded";

const SHUTDOWN: Duration = Duration::from_secs(20);
pub const POLL: Duration = Duration::from_millis(50);

static RUNS: AtomicUsize = AtomicUsize::new(0);

/// 一个用例的工作目录：服务进程与命令进程共用其中的 SQLite Task 存储与地址文件路径。
pub struct Workdir {
    dir: tempfile::TempDir,
    redis: Option<(String, String)>,
}

impl Workdir {
    pub fn create() -> Self {
        Self {
            dir: tempfile::tempdir().expect("temporary working directory"),
            redis: None,
        }
    }

    /// Task 存储接入 `KXED_TEST_TASK_REDIS_URL` 指向的专用 Redis 或 Valkey，每个工作目录独占一个 namespace。
    pub fn on_redis() -> Self {
        let url = std::env::var("KXED_TEST_TASK_REDIS_URL")
            .expect("KXED_TEST_TASK_REDIS_URL must select a dedicated Redis or Valkey instance");
        let run = RUNS.fetch_add(1, Ordering::SeqCst);
        let namespace = format!("smoke-{}-{run}", std::process::id());
        Self {
            redis: Some((url, namespace)),
            ..Self::create()
        }
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn addr_file(&self) -> PathBuf {
        self.path().join("addr.json")
    }

    pub fn tasks_url(&self) -> String {
        match &self.redis {
            Some((url, _)) => url.clone(),
            None => format!(
                "sqlite://{}?mode=rwc",
                self.path().join("tasks.sqlite").display()
            ),
        }
    }

    /// 服务部署配置；命令进程拿到同一份，由框架改写成不监听、不执行的单进程。
    fn env(&self) -> Vec<(&'static str, String)> {
        let any = "127.0.0.1:0".to_owned();
        let mut env = vec![
            ("KXED__SERVER__HTTP__BIND", any.clone()),
            ("KXED__SERVER__MANAGEMENT__BIND", any.clone()),
            ("KXED__SERVER__TCP__BIND", any.clone()),
            ("KXED__SERVER__UDP__BIND", any.clone()),
            ("KXED__FABRIC__CLUSTER__BIND", any.clone()),
            ("KXED__FABRIC__GOSSIP__BIND", any),
            (
                "KXED__SERVER__ADDR_FILE",
                self.addr_file().display().to_string(),
            ),
            ("KXED__TASKS__STORAGE__URL", self.tasks_url()),
        ];
        if let Some((_, namespace)) = &self.redis {
            env.push(("KXED__TASKS__STORAGE__NAMESPACE", namespace.clone()));
        }
        env
    }

    pub fn command(&self, args: &[&str], env: &[(&str, &str)]) -> Command {
        self.command_of(env!("CARGO_BIN_EXE_kxed-smoke"), args, env)
    }

    /// 同一份部署环境下执行 crate 里的另一个 binary。
    pub fn command_of(&self, exe: &str, args: &[&str], env: &[(&str, &str)]) -> Command {
        let mut command = Command::new(exe);
        command
            .env_clear()
            .current_dir(self.path())
            .stdin(Stdio::null())
            .args(args)
            .envs(self.env())
            .envs(env.iter().copied());
        command
    }
}

pub struct Outcome {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Outcome {
    pub fn expect_code(&self, code: i32) -> &Self {
        assert_eq!(self.code, Some(code), "{self}");
        self
    }

    pub fn json(&self) -> Value {
        serde_json::from_str(&self.stdout)
            .unwrap_or_else(|error| panic!("stdout is not one JSON document ({error}): {self}"))
    }
}

impl std::fmt::Display for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "exit {:?}\n--- stdout\n{}\n--- stderr\n{}",
            self.code, self.stdout, self.stderr
        )
    }
}

/// `--json` 下错误是 stderr 上的一行 JSON 文档；同一个流里还有日志行，按文档的开头找它。
pub fn json_error(outcome: &Outcome) -> Value {
    let line = outcome
        .stderr
        .lines()
        .find(|line| line.starts_with("{\"error\""))
        .unwrap_or_else(|| panic!("no JSON error document on stderr: {outcome}"));
    let document: Value = serde_json::from_str(line)
        .unwrap_or_else(|error| panic!("the error line is not JSON ({error}): {outcome}"));
    document["error"].clone()
}

/// 以服务部署的同一份环境执行一条命令；stdin 为空、stdout 与 stderr 不是 TTY。
pub fn cli(work: &Workdir, args: &[&str]) -> Outcome {
    cli_with(work, args, &[])
}

pub fn cli_with(work: &Workdir, args: &[&str], env: &[(&str, &str)]) -> Outcome {
    collect(work.command(args, env), work, None)
}

/// stdin 是管道，写入 `input` 后关闭，命令读到的就是这些内容。
pub fn cli_stdin(work: &Workdir, args: &[&str], input: &str) -> Outcome {
    collect(work.command(args, &[]), work, Some(input))
}

/// 执行 crate 里的另一个 binary。
pub fn run_bin(work: &Workdir, exe: &str, args: &[&str]) -> Outcome {
    collect(work.command_of(exe, args, &[]), work, None)
}

/// 去掉部署环境里的若干变量后执行，例如不配 management 监听。
pub fn cli_without(work: &Workdir, args: &[&str], unset: &[&str]) -> Outcome {
    let mut command = work.command(args, &[]);
    for key in unset {
        command.env_remove(key);
    }
    collect(command, work, None)
}

fn collect(mut command: Command, work: &Workdir, input: Option<&str>) -> Outcome {
    let run = RUNS.fetch_add(1, Ordering::SeqCst);
    let stdout_path = work.path().join(format!("cli-{run}.stdout"));
    let stderr_path = work.path().join(format!("cli-{run}.stderr"));
    let stdout = std::fs::File::create(&stdout_path).expect("create stdout file");
    let stderr = std::fs::File::create(&stderr_path).expect("create stderr file");
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = command
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("spawn kxed-smoke command");
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin.write_all(input.as_bytes()).expect("write stdin");
    }
    let status = wait_for_exit(&mut child, EVENT_LIMIT);
    Outcome {
        code: status.code(),
        stdout: std::fs::read_to_string(stdout_path).expect("read stdout"),
        stderr: std::fs::read_to_string(stderr_path).expect("read stderr"),
    }
}

/// 后台运行的 kxed-smoke 进程，stdout 与 stderr 合写到一个日志文件；结束时（含 panic）SIGKILL。
pub struct Running {
    pub child: Child,
    pub log: PathBuf,
}

impl Running {
    pub fn spawn(work: &Workdir, args: &[&str], env: &[(&str, &str)]) -> Self {
        let run = RUNS.fetch_add(1, Ordering::SeqCst);
        let log = work.path().join(format!("process-{run}.log"));
        let stdout = std::fs::File::create(&log).expect("create process log");
        let stderr = stdout.try_clone().expect("share process log");
        let child = work
            .command(args, env)
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr))
            .spawn()
            .expect("spawn kxed-smoke");
        Self { child, log }
    }

    pub fn output(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    pub fn wait_for_log(&mut self, marker: &str) {
        let deadline = Instant::now() + EVENT_LIMIT;
        while !self.output().contains(marker) {
            if let Some(status) = self.child.try_wait().expect("poll kxed-smoke") {
                panic!("kxed-smoke exited with {status} before logging {marker:?}");
            }
            assert!(
                Instant::now() < deadline,
                "no {marker:?} within {EVENT_LIMIT:?}"
            );
            std::thread::sleep(POLL);
        }
    }

    pub fn signal(&self, signal: &str) {
        send_signal(signal, self.child.id());
    }

    pub fn wait(&mut self) -> ExitStatus {
        wait_for_exit(&mut self.child, SHUTDOWN)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        if std::thread::panicking() {
            eprintln!("kxed-smoke output:\n{}", self.output());
        }
    }
}

pub fn send_signal(signal: &str, pid: u32) {
    let pid = pid.to_string();
    let sent = Command::new("kill")
        .args([signal, &pid])
        .status()
        .expect("run kill");
    assert!(sent.success(), "kill {signal} {pid} returned {sent}");
}

/// 冻结一个进程直到本值析构：用例中途 panic 时进程也会被放开，集群的收尾不会等一个停住的成员。
pub struct Frozen(u32);

impl Frozen {
    pub fn freeze(pid: u32) -> Self {
        send_signal("-STOP", pid);
        Self(pid)
    }
}

impl Drop for Frozen {
    fn drop(&mut self) {
        let _ = Command::new("kill")
            .args(["-CONT", &self.0.to_string()])
            .status();
    }
}

pub fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + EVENT_LIMIT;
    while !done() {
        assert!(
            Instant::now() < deadline,
            "{what}: not within {EVENT_LIMIT:?}"
        );
        std::thread::sleep(POLL);
    }
}

pub fn wait_for_exit(child: &mut Child, limit: Duration) -> ExitStatus {
    let deadline = Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait().expect("poll kxed-smoke") {
            return status;
        }
        assert!(
            Instant::now() < deadline,
            "kxed-smoke did not exit within {limit:?}"
        );
        std::thread::sleep(POLL);
    }
}

/// 表格 JSON 的行：未分页是数组，分页是 `{items, next}`。
pub fn rows(document: &Value) -> &Vec<Value> {
    document
        .as_array()
        .or_else(|| document["items"].as_array())
        .unwrap_or_else(|| panic!("not a table document: {document}"))
}

pub fn row_where<'a>(document: &'a Value, key: &str, value: &str) -> Option<&'a Value> {
    rows(document).iter().find(|row| row[key] == value)
}
