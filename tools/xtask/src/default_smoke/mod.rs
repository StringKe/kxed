mod rooms;

use crate::protocol::{self, http, Options};
use crate::support::{
    self,
    jwt::Signer,
    process::{self, ensure_running, force_cleanup, stop_cleanly, ChildGuard},
};
use anyhow::{bail, ensure, Context, Result};
use std::fs::File;
use std::io::Read;
use std::net::{TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const TCP_PORTS: &[u16] = &[8080, 9443, 7900];
const UDP_PORTS: &[u16] = &[9444, 7901];
const MAX_FAILURE_LOG_BYTES: usize = 1_048_576;

pub fn run() -> Result<()> {
    if !cfg!(unix) {
        bail!("default-process-smoke requires POSIX SIGTERM semantics");
    }
    require_ports_available()?;
    let target = build_examples()?;
    run_full_backend(&target.join("kxed-full-backend"))?;
    require_ports_available()?;
    run_hello(&target.join("kxed-example-hello"))?;
    require_ports_available()?;
    println!("PASS: zero-environment process smoke");
    Ok(())
}

fn build_examples() -> Result<PathBuf> {
    let root = support::workspace_root();
    support::run(Command::new("cargo").current_dir(&root).args([
        "build",
        "--locked",
        "-p",
        "kxed-example-full-backend",
        "-p",
        "kxed-example-hello",
    ]))?;
    Ok(support::target_directory(&root)?.join("debug"))
}

fn require_ports_available() -> Result<()> {
    process::require_ports_available(TCP_PORTS, UDP_PORTS)
}

fn run_full_backend(binary: &Path) -> Result<()> {
    let temporary = tempfile::Builder::new()
        .prefix("kxed-full-smoke-")
        .tempdir()?;
    let log = temporary.path().join("process.log");
    let signer = Signer::local_example()?;
    let mut process = launch(binary, &log)?;
    let result = (|| {
        protocol::run(&Options {
            signer: signer.clone(),
            host: "127.0.0.1".to_owned(),
            http_host: "127.0.0.1".to_owned(),
            public_only: false,
            public_metrics_denied: false,
            min_mapper_pids: 1,
            http_port: 8080,
            tcp_port: 9443,
            udp_port: 9444,
            management_host: "127.0.0.1".to_owned(),
            management_port: None,
            wait_for_cron: true,
        })?;
        ensure_running(&mut process, "full-backend")?;
        rooms::check(&signer)?;
        assert_single_node_metrics()?;
        assert_tcp_bound(7900)?;
        assert_udp_bound(7901)?;
        stop_cleanly(&mut process, Duration::from_secs(20))
    })();
    finish_process_result(&mut process, &log, result)?;
    println!("PASS: full-backend defaults, N=1 Fabric, Resident tick with affine settlement and SIGTERM exit 0");
    Ok(())
}

fn run_hello(binary: &Path) -> Result<()> {
    let temporary = tempfile::Builder::new()
        .prefix("kxed-hello-smoke-")
        .tempdir()?;
    let log = temporary.path().join("process.log");
    let mut process = launch(binary, &log)?;
    let result = (|| {
        protocol::retry("hello HTTP", Duration::from_secs(30), || {
            ensure_running(&mut process, "hello")?;
            let response = http::request_to("127.0.0.1", 8080, "127.0.0.1", "GET", "/", None)?;
            ensure!(response.status == 200, "hello returned {}", response.status);
            ensure!(
                response.body == b"hello from kxed\n",
                "unexpected hello body"
            );
            Ok(())
        })?;
        stop_cleanly(&mut process, Duration::from_secs(20))
    })();
    finish_process_result(&mut process, &log, result)?;
    println!("PASS: hello default HTTP and SIGTERM exit 0");
    Ok(())
}

fn launch(binary: &Path, log_path: &Path) -> Result<ChildGuard> {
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
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr))
        .spawn()
        .map(ChildGuard::new)
        .with_context(|| format!("could not launch {}", binary.display()))
}

fn finish_process_result(process: &mut Child, log: &Path, result: Result<()>) -> Result<()> {
    if let Err(error) = result {
        force_cleanup(process);
        let output = read_failure_log(log);
        eprintln!("{output}");
        return Err(error);
    }
    Ok(())
}

fn read_failure_log(path: &Path) -> String {
    let read = || -> std::io::Result<Vec<u8>> {
        let file = File::open(path)?;
        let mut bytes = Vec::with_capacity(MAX_FAILURE_LOG_BYTES.min(64 * 1_024));
        file.take((MAX_FAILURE_LOG_BYTES + 1) as u64)
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    match read() {
        Ok(mut bytes) => {
            let truncated = bytes.len() > MAX_FAILURE_LOG_BYTES;
            bytes.truncate(MAX_FAILURE_LOG_BYTES);
            let mut output = String::from_utf8_lossy(&bytes).into_owned();
            if truncated {
                output.push_str("\nprocess log truncated at 1 MiB");
            }
            output
        }
        Err(error) => format!("could not read process log: {error}"),
    }
}

fn assert_single_node_metrics() -> Result<()> {
    let response = http::request_to("127.0.0.1", 8080, "127.0.0.1", "GET", "/metrics", None)?;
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
