//! 按教程一节的验证步骤运行构建好的 binary：启动、等就绪、执行命令并比对输出、停掉指定进程，节末逐个 SIGTERM 并要求干净退出。
//! 没有 `bash run` 的节按教程开头的约定先用零配置 `cargo run` 起一个进程。

use super::address::{launch_env, port_of, PortMap};
use super::expect;
use super::script::Step;
use crate::protocol::http::request_to;
use crate::protocol::ws_client::WsClient;
use crate::support::failure_log_tail;
use crate::support::process::{ensure_running, stop_cleanly, ChildGuard};
use anyhow::{bail, Context, Result};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const READY_TIMEOUT: Duration = Duration::from_secs(120);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);
const STOP_TIMEOUT: Duration = Duration::from_secs(30);
const FRAME_TIMEOUT: Duration = Duration::from_secs(10);

pub(super) struct Section<'a> {
    pub binary: &'a Path,
    pub project: &'a Path,
    /// 与前面的编译阶段共用同一个 `CARGO_TARGET_DIR`：教程里的 `cargo run` 因此只做链接，不必重新编译整棵依赖树。
    pub cargo_target: &'a Path,
    /// 本节进程日志与命令输出的目录。
    pub logs: PathBuf,
}

struct Process {
    http: u16,
    child: ChildGuard,
    log: PathBuf,
    ready: bool,
}

struct Runner<'a> {
    section: &'a Section<'a>,
    ports: PortMap,
    processes: Vec<Process>,
}

pub(super) fn run(section: &Section<'_>, steps: &[Step]) -> Result<()> {
    if fs::metadata(&section.logs).is_ok() {
        fs::remove_dir_all(&section.logs)
            .with_context(|| format!("remove {}", section.logs.display()))?;
    }
    fs::create_dir_all(&section.logs)
        .with_context(|| format!("create {}", section.logs.display()))?;
    let mut runner = Runner {
        section,
        ports: PortMap::reserve(steps)?,
        processes: Vec::new(),
    };
    if !steps.iter().any(|step| matches!(step, Step::Run { .. })) {
        runner.start(0, &[])?;
    }
    for step in steps {
        match step {
            Step::Run { line, env } => runner.start(*line, env)?,
            Step::Exec {
                line,
                script,
                input,
                expected,
            } => runner
                .exec(*line, script, input, expected.as_deref())
                .with_context(|| format!("guide line {line}"))?,
            Step::Stop { line, address } => runner
                .stop(port_of(address)?)
                .with_context(|| format!("guide line {line}"))?,
        }
    }
    for process in std::mem::take(&mut runner.processes) {
        finish(process)?;
    }
    Ok(())
}

impl Runner<'_> {
    /// 与在跑进程同一 HTTP 地址的新进程对应修改配置重启，先停掉原进程。
    fn start(&mut self, line: usize, env: &[(String, String)]) -> Result<()> {
        let merged = launch_env(env, self.ports.pin_default_cluster())?;
        let http = port_of(&merged["KXED__SERVER__HTTP__BIND"])?;
        self.stop_if_running(http)?;
        let log = self
            .section
            .logs
            .join(format!("process-{http}-line-{line}.log"));
        let output = File::create(&log).with_context(|| format!("create {}", log.display()))?;
        let mut command = Command::new(self.section.binary);
        command
            .current_dir(self.section.project)
            .stdin(Stdio::null())
            .stdout(output.try_clone()?)
            .stderr(output);
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("KXED") {
                command.env_remove(key);
            }
        }
        let fabric_toml =
            fs::read_to_string(self.section.project.join("config/fabric.toml")).unwrap_or_default();
        if fabric_toml.contains("multicast") {
            let group_id = format!("kxed-guide-{}", self.ports.multicast_port());
            command.env("KXED__FABRIC__CLUSTER__ID", group_id);
            command.env(
                "KXED__FABRIC__DISCOVERY__MULTICAST_ADDR",
                format!("239.255.77.88:{}", self.ports.multicast_port()),
            );
        }
        let directory = self.section.project.to_string_lossy();
        for (key, value) in merged {
            command.env(key, self.ports.apply(&value.replace("$PWD", &directory)));
        }
        let child = command
            .spawn()
            .with_context(|| format!("start {}", self.section.binary.display()))?;
        self.processes.push(Process {
            http,
            child: ChildGuard::new(child),
            log,
            ready: false,
        });
        Ok(())
    }

    fn stop_if_running(&mut self, http: u16) -> Result<()> {
        match self
            .processes
            .iter()
            .position(|process| process.http == http)
        {
            Some(index) => finish(self.processes.remove(index)),
            None => Ok(()),
        }
    }

    fn stop(&mut self, http: u16) -> Result<()> {
        if !self.processes.iter().any(|process| process.http == http) {
            bail!("no running process listens on 127.0.0.1:{http}");
        }
        self.stop_if_running(http)
    }

    /// 刚启动的进程全部 ready 后才执行命令；多进程的 quorum 要等全部成员起来才成立，所以不逐个等。
    fn wait_ready(&mut self) -> Result<()> {
        let deadline = Instant::now() + READY_TIMEOUT;
        for process in self.processes.iter_mut().filter(|process| !process.ready) {
            let port = self.ports.port(process.http)?;
            loop {
                if let Err(error) = ensure_running(&mut process.child, "guide process") {
                    bail!("{error:#}\n{}", failure_log_tail(&process.log));
                }
                let status = request_to("127.0.0.1", port, "127.0.0.1", "GET", "/readyz", None)
                    .map(|response| response.status);
                if status.is_ok_and(|status| status == 200) {
                    process.ready = true;
                    break;
                }
                if Instant::now() >= deadline {
                    bail!(
                        "/readyz on 127.0.0.1:{port} did not return 200 within {}s\n{}",
                        READY_TIMEOUT.as_secs(),
                        failure_log_tail(&process.log)
                    );
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        Ok(())
    }

    fn exec(
        &mut self,
        line: usize,
        script: &str,
        input: &[String],
        expected: Option<&str>,
    ) -> Result<()> {
        self.wait_ready()?;
        let script = self.ports.apply(script);
        println!("guide-check: line {line}: {}", script.trim());
        // 教程里的 `cargo run -- <command>` 对应应用自带运维命令，直接替换为已构建的 binary 执行。
        let script = match script.trim().strip_prefix("cargo run -- ") {
            Some(args) => format!("'{}' {args}", self.section.binary.display()),
            None => script,
        };
        let actual = match script.trim().strip_prefix("websocat ") {
            Some(url) => websocket(url.trim(), input, expected.unwrap_or_default())?,
            None => self.shell(line, &script)?,
        };
        if let Some(expected) = expected {
            if !expect::matches(expected, &actual) {
                bail!("output differs from the guide\nexpected:\n{expected}\nactual:\n{actual}");
            }
        }
        Ok(())
    }

    fn shell(&self, line: usize, script: &str) -> Result<String> {
        let stdout = self.section.logs.join(format!("exec-line-{line}.out"));
        let stderr = self.section.logs.join(format!("exec-line-{line}.err"));
        let mut child = Command::new("sh")
            .args(["-c", script])
            .current_dir(self.section.project)
            .env("CARGO_TARGET_DIR", self.section.cargo_target)
            .env("CARGO_INCREMENTAL", "0")
            .stdin(Stdio::null())
            .stdout(File::create(&stdout)?)
            .stderr(File::create(&stderr)?)
            .spawn()
            .context("start sh")?;
        let deadline = Instant::now() + COMMAND_TIMEOUT;
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                bail!(
                    "command did not finish within {}s",
                    COMMAND_TIMEOUT.as_secs()
                );
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let output = fs::read_to_string(&stdout)?;
        if !status.success() {
            let errors = fs::read_to_string(&stderr)?;
            bail!("command returned {status}\nstdout:\n{output}\nstderr:\n{errors}");
        }
        Ok(output)
    }
}

/// 代替 `websocat`：逐行发送输入帧，收够预期输出的行数为止，每帧一行。
fn websocket(url: &str, input: &[String], expected: &str) -> Result<String> {
    let Some(rest) = url.strip_prefix("ws://") else {
        bail!("websocat target `{url}` is not a ws:// URL");
    };
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let port = port_of(authority)?;
    let path = if path.is_empty() { "/" } else { path };
    let mut client = WsClient::connect("127.0.0.1", port, authority, path, FRAME_TIMEOUT)?;
    for frame in input {
        client.send_text(frame)?;
    }
    let mut output = String::new();
    for _ in expected.lines().filter(|line| !line.trim().is_empty()) {
        output.push_str(&client.recv()?.into_text()?);
        output.push('\n');
    }
    let _ = client.close_normally();
    Ok(output)
}

fn finish(mut process: Process) -> Result<()> {
    stop_cleanly(&mut process.child, STOP_TIMEOUT).with_context(|| {
        format!(
            "stop the process on port {}\n{}",
            process.http,
            failure_log_tail(&process.log)
        )
    })
}
