mod rooms;

use crate::protocol::{self, Options, http};
use crate::support::{
    self,
    jwt::Signer,
    process::{ChildGuard, ensure_running, force_cleanup, stop_cleanly},
    smoke_ports::{self, SmokePorts},
};
use anyhow::{Context, Result, bail, ensure};
use std::fs::File;
use std::net::{TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// 示例不带任何环境变量时的监听地址；改了 base 才注入 bind 变量。
const DEFAULT_PORTS: SmokePorts = SmokePorts {
    http: 8080,
    tcp: 9443,
    udp: 9444,
    cluster: 7900,
    gossip: 7901,
};

pub fn ports() -> Result<SmokePorts> {
    SmokePorts::resolve(0, DEFAULT_PORTS)
}

pub fn run() -> Result<()> {
    if !cfg!(unix) {
        bail!("default-process-smoke requires POSIX SIGTERM semantics");
    }
    let ports = ports()?;
    ports.require_available()?;
    let target = build_examples()?;
    run_full_backend(&target.join("kxed-example-full-backend"), &ports)?;
    ports.require_available()?;
    run_hello(&target.join("kxed-example-hello"), &ports)?;
    ports.require_available()?;
    // `config check` 不连库，库地址只需通过 section 校验；fly-tenant 的必填键只有 `fly.accounts.totp_key`，种子密码只有 `db seed` 要，不给也要通过。
    let totp_key = "0".repeat(64);
    let fly_env = [
        (
            "KXED__DATABASE__URL",
            "sqlite://config-check.sqlite?mode=rwc",
        ),
        ("KXED__FLY__ACCOUNTS__TOTP_KEY", totp_key.as_str()),
    ];
    crate::config_check::expect_pass("kxed-example-fly-tenant", &fly_env)?;
    crate::config_check::expect_fail(
        "kxed-example-fly-tenant",
        &fly_env[..1],
        &["KXED__FLY__ACCOUNTS__TOTP_KEY"],
    )?;
    let label = if smoke_ports::overridden()? {
        format!("{}={}", smoke_ports::BASE_VARIABLE, ports.http)
    } else {
        "zero-environment".to_owned()
    };
    println!("PASS: {label} process smoke");
    Ok(())
}

pub fn build_examples() -> Result<PathBuf> {
    let root = support::workspace_root();
    support::run(Command::new("cargo").current_dir(&root).args([
        "build",
        "--locked",
        "-p",
        "kxed-example-full-backend",
        "-p",
        "kxed-example-hello",
        "-p",
        "kxed-example-fly-tenant",
    ]))?;
    Ok(support::target_directory(&root)?.join("debug"))
}

/// 默认端口下不注入任何变量，证明示例只靠自带配置即可启动；改了 base 才写入 bind 变量。full-backend 的 fabric.toml 显式写了 7900/7901，hello 无配置、Fabric 由内核分配端口，只省去 TCP 与 UDP 监听键。
fn bind_env(ports: &SmokePorts, business_listeners: bool) -> Result<Vec<(&'static str, String)>> {
    if !smoke_ports::overridden()? {
        return Ok(Vec::new());
    }
    Ok(ports.bind_env(business_listeners))
}

fn run_full_backend(binary: &Path, ports: &SmokePorts) -> Result<()> {
    let temporary = tempfile::Builder::new()
        .prefix("kxed-full-smoke-")
        .tempdir()?;
    let log = temporary.path().join("process.log");
    let signer = Signer::local_example()?;
    let mut process = launch(binary, &log, &bind_env(ports, true)?)?;
    let options = Options {
        signer: signer.clone(),
        host: "127.0.0.1".to_owned(),
        http_host: "127.0.0.1".to_owned(),
        public_only: false,
        public_metrics_denied: false,
        min_mapper_pids: 1,
        http_port: ports.http,
        tcp_port: ports.tcp,
        udp_port: ports.udp,
        management_host: "127.0.0.1".to_owned(),
        management_port: None,
        wait_for_cron: false,
    };
    let result = (|| {
        protocol::check(&options)?;
        // 示例启动时注册的心跳是 0/30，首次触发要等到墙钟 :00/:30；改用每秒一次的计划证明 Cron 触发。
        protocol::retry("cron tick schedule", Duration::from_secs(10), || {
            http::ok(&options, "POST", "/cron/tick", None)
        })?;
        ensure_running(&mut process, "full-backend")?;
        rooms::check(&signer, ports.http)?;
        http::check_cron(&options)?;
        assert_single_node_metrics(ports.http)?;
        assert_tcp_bound(ports.cluster)?;
        assert_udp_bound(ports.gossip)?;
        stop_cleanly(&mut process, Duration::from_secs(20))
    })();
    finish_process_result(&mut process, &log, result)?;
    println!(
        "PASS: full-backend defaults, N=1 Fabric, Resident tick with affine settlement and SIGTERM exit 0"
    );
    Ok(())
}

fn run_hello(binary: &Path, ports: &SmokePorts) -> Result<()> {
    let temporary = tempfile::Builder::new()
        .prefix("kxed-hello-smoke-")
        .tempdir()?;
    let log = temporary.path().join("process.log");
    let mut process = launch(binary, &log, &bind_env(ports, false)?)?;
    let status = || -> Result<u16> {
        let response = http::request_to("127.0.0.1", ports.http, "127.0.0.1", "GET", "/", None)?;
        Ok(response.status)
    };
    let result = (|| {
        protocol::retry("hello HTTP", Duration::from_secs(30), || {
            ensure_running(&mut process, "hello")?;
            let response =
                http::request_to("127.0.0.1", ports.http, "127.0.0.1", "GET", "/", None)?;
            ensure!(response.status == 200, "hello returned {}", response.status);
            ensure!(
                response.body == b"hello from kxed\n",
                "unexpected hello body"
            );
            Ok(())
        })?;
        // hello 没有 Task 声明，不打开 Task 存储：`down` 与 `up` 经工作目录下的维护文件到达服务进程。
        maintenance_command(binary, temporary.path(), &["down", "--force"])?;
        ensure!(
            temporary.path().join("kxed-maintenance").is_file(),
            "down did not write the maintenance file"
        );
        protocol::retry("hello maintenance", Duration::from_secs(30), || {
            ensure!(status()? == 503, "hello still serves during maintenance");
            Ok(())
        })?;
        maintenance_command(binary, temporary.path(), &["up"])?;
        protocol::retry("hello after up", Duration::from_secs(30), || {
            ensure!(status()? == 200, "hello still in maintenance after up");
            Ok(())
        })?;
        stop_cleanly(&mut process, Duration::from_secs(20))
    })();
    finish_process_result(&mut process, &log, result)?;
    println!(
        "PASS: hello default HTTP, down and up through the working-directory maintenance file, and SIGTERM exit 0"
    );
    Ok(())
}

fn maintenance_command(binary: &Path, directory: &Path, args: &[&str]) -> Result<()> {
    let output = Command::new(binary)
        .current_dir(directory)
        .env_clear()
        .args(args)
        .stdin(Stdio::null())
        .output()?;
    ensure!(
        output.status.success(),
        "hello {args:?} exited with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

fn launch(binary: &Path, log_path: &Path, env: &[(&str, String)]) -> Result<ChildGuard> {
    ensure!(
        binary.is_file(),
        "missing example binary: {}",
        binary.display()
    );
    let stdout = File::create(log_path)?;
    let stderr = stdout.try_clone()?;
    Command::new(binary)
        .current_dir(log_path.parent().context("process log has no directory")?)
        .env_clear()
        .envs(env.iter().map(|(key, value)| (*key, value)))
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr))
        .spawn()
        .map(ChildGuard::new)
        .with_context(|| format!("could not launch {}", binary.display()))
}

fn finish_process_result(process: &mut Child, log: &Path, result: Result<()>) -> Result<()> {
    if let Err(error) = result {
        force_cleanup(process);
        eprintln!("{}", support::failure_log_tail(log));
        return Err(error);
    }
    Ok(())
}

fn assert_single_node_metrics(port: u16) -> Result<()> {
    let response = http::request_to("127.0.0.1", port, "127.0.0.1", "GET", "/metrics", None)?;
    ensure!(
        response.status == 200,
        "metrics returned {}",
        response.status
    );
    ensure!(metric(&response.body, "kxed_fabric_live_nodes")? == 1.0);
    ensure!(metric(&response.body, "kxed_fabric_sessions")? == 0.0);
    Ok(())
}

fn metric(payload: &[u8], name: &str) -> Result<f64> {
    let text = std::str::from_utf8(payload)?;
    for line in text.lines() {
        if let Some(value) = line.strip_prefix(&format!("{name} ")) {
            return Ok(value.parse()?);
        }
    }
    bail!("metric {name} is absent")
}

fn assert_tcp_bound(port: u16) -> Result<()> {
    match TcpListener::bind(("127.0.0.1", port)) {
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => Ok(()),
        Err(error) => Err(error.into()),
        Ok(_) => bail!("127.0.0.1:{port} was not occupied"),
    }
}

fn assert_udp_bound(port: u16) -> Result<()> {
    match UdpSocket::bind(("127.0.0.1", port)) {
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => Ok(()),
        Err(error) => Err(error.into()),
        Ok(_) => bail!("127.0.0.1:{port} was not occupied"),
    }
}
