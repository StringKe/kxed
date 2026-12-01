//! `desktop/` 独立 workspace：锁从根锁派生，gate 的 `desktop-check` 核对锁、格式、clippy、测试与 advisory；Windows 目标由 `windows-check` 覆盖，这里只查本机目标。

mod hardened;

use crate::fuzz::drift;
use crate::support;
use anyhow::{bail, Context, Result};
use std::fs;
use std::process::{Command, Stdio};

pub const USAGE: &str = "desktop lock | check | example";
const MANIFEST: &str = "desktop/Cargo.toml";
const EXAMPLE_CONF: &str = "desktop/example/tauri.conf.json";

/// 示例应用跑的三种配置：模式名与远程是否从描述里隐去 `desk.local.`。
const MODES: [(&str, Option<bool>); 3] = [
    ("local", None),
    ("remote", Some(false)),
    ("mixed", Some(true)),
];

pub fn run(args: Vec<String>) -> Result<()> {
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["lock"] => lock(),
        ["check"] => check(),
        ["example"] => example(),
        _ => bail!("usage: cargo xtask {USAGE}"),
    }
}

/// 从根锁复制后让 cargo 只补 desktop 独有的包并删掉未用条目，共有包沿用根锁版本。
pub(crate) fn sync_lock() -> Result<()> {
    lock()
}

fn lock() -> Result<()> {
    let root = support::workspace_root();
    let lock = root.join("desktop/Cargo.lock");
    fs::copy(root.join("Cargo.lock"), &lock)
        .with_context(|| format!("could not write {}", lock.display()))?;
    support::run(
        Command::new("cargo")
            .current_dir(&root)
            .stdout(Stdio::null())
            .args([
                "metadata",
                "--all-features",
                "--format-version",
                "1",
                "--manifest-path",
                MANIFEST,
            ]),
    )?;
    lock_current()
}

fn lock_current() -> Result<()> {
    let root = support::workspace_root();
    let shared = support::metadata(&root, None)?;
    let desktop = support::metadata(&root, Some(MANIFEST))
        .context("desktop/Cargo.lock is missing or stale; run `cargo xtask desktop lock`")?;
    let problems = drift(&shared, &desktop)?;
    if !problems.is_empty() {
        bail!(
            "desktop/Cargo.lock diverges from Cargo.lock; run `cargo xtask desktop lock`:\n{}",
            problems.join("\n")
        );
    }
    println!("desktop/Cargo.lock is current and every package shared with Cargo.lock has the same version and source");
    Ok(())
}

/// gate 的 `desktop-check`。advisory 用 `desktop/deny.toml`：只看 macOS 与 Windows 的依赖图，不开 ignore。
pub fn check() -> Result<()> {
    lock_current()?;
    let root = support::workspace_root();
    for args in commands() {
        support::run(
            Command::new("cargo")
                .current_dir(root.join("desktop"))
                .env("CARGO_INCREMENTAL", "0")
                .args(args),
        )?;
    }
    Ok(())
}

/// 在真实 wry 窗口里跑 `desktop/example`：三种配置各起一次桌面应用，页面自己调用并交回检查结果，每种配置必须打印 `RESULT PASS <模式>`；macOS 上跑的是 hardened runtime 签名副本，会在桌面上开窗口，所以不进 gate。
fn example() -> Result<()> {
    let root = support::workspace_root();
    example_csp(&root)?;
    let desktop = root.join("desktop");
    support::run(Command::new("cargo").current_dir(&desktop).args([
        "build",
        "--locked",
        "-p",
        "kxed-tauri-example",
    ]))?;
    let bin = hardened::prepare(&desktop.join("target/debug"))?;
    let mut failed = Vec::new();
    for (mode, hide_local) in MODES {
        let mut remote = None;
        let mut app = Command::new(bin.join("kxed-tauri-example"));
        app.args(["--mode", mode]);
        if let Some(hide_local) = hide_local {
            let (child, address) = start_remote(&bin, hide_local)?;
            app.args(["--remote", &address]);
            remote = Some(child);
        }
        let stdout = if mode == "local" {
            with_second_launch(&mut app, &mut failed)?
        } else {
            let output = support::output(&mut app)?;
            eprint!("{}", String::from_utf8_lossy(&output.stderr));
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        print!("{stdout}");
        if let Some(mut child) = remote {
            drop(child.stdin.take());
            child.wait()?;
        }
        if !stdout
            .lines()
            .any(|line| line == format!("RESULT PASS {mode}"))
        {
            failed.push(mode);
        }
    }
    if !failed.is_empty() {
        bail!("the desktop example failed in: {}", failed.join(", "));
    }
    println!("the desktop example passed in local, remote and mixed placement, and a second launch handed over to the first");
    Ok(())
}

/// 示例的 `app.security.csp` 必须是真实策略：`null` 会关掉 Tauri 的 CSP，三种配置都在没有 CSP 的前端上通过就证明不了什么。
fn example_csp(root: &std::path::Path) -> Result<()> {
    let path = root.join(EXAMPLE_CONF);
    let text =
        fs::read_to_string(&path).with_context(|| format!("could not read {}", path.display()))?;
    let conf: serde_json::Value = serde_json::from_str(&text)
        .with_context(|| format!("{} is not valid JSON", path.display()))?;
    check_csp(&conf["app"]["security"]["csp"])?;
    check_minimum_system(&conf["bundle"]["macOS"]["minimumSystemVersion"])
}

/// `open_page` 的 per-label 数据存储要 macOS 14，打包声明低于 14 或缺失会让低版本 macOS 安装通过却在运行期被拒。
fn check_minimum_system(version: &serde_json::Value) -> Result<()> {
    let major = version
        .as_str()
        .and_then(|text| text.split('.').next())
        .and_then(|major| major.parse::<u32>().ok());
    match major {
        Some(major) if major >= 14 => Ok(()),
        _ => bail!("{EXAMPLE_CONF} must set bundle.macOS.minimumSystemVersion to 14.0 or later, not {version}"),
    }
}

fn check_csp(csp: &serde_json::Value) -> Result<()> {
    let Some(policy) = csp.as_str() else {
        bail!("{EXAMPLE_CONF} must set app.security.csp to a policy string, not {csp}");
    };
    for required in [
        "default-src 'self'",
        "connect-src ipc: http://ipc.localhost",
    ] {
        if !policy.contains(required) {
            bail!("the example CSP `{policy}` lacks `{required}`");
        }
    }
    Ok(())
}

/// 第一个实例打印 `STARTED` 之后再启动同样参数的第二个：第二个须在 `SECOND_LAUNCH_LIMIT` 内以 0 退出且不打印 `STARTED`，第一个照常跑完并打印 `RESULT`。
fn with_second_launch(app: &mut Command, failed: &mut Vec<&'static str>) -> Result<String> {
    println!("+ {} (then a second launch)", support::command_display(app));
    let mut first = app
        .stdout(Stdio::piped())
        .spawn()
        .context("could not start the desktop example")?;
    let stdout = first
        .stdout
        .take()
        .context("the desktop example has no stdout")?;
    let (lines, received) = std::sync::mpsc::channel::<String>();
    let reader = std::thread::spawn(move || {
        for line in std::io::BufRead::lines(std::io::BufReader::new(stdout)).map_while(Result::ok) {
            if lines.send(line).is_err() {
                break;
            }
        }
    });
    let mut text = String::new();
    loop {
        let Ok(line) = received.recv_timeout(STARTUP_LIMIT) else {
            let _ = first.kill();
            bail!("the first desktop example did not print STARTED: {text}");
        };
        text.push_str(&line);
        text.push('\n');
        if line.starts_with("STARTED ") {
            break;
        }
    }
    let second = second_launch(app);
    for line in received {
        text.push_str(&line);
        text.push('\n');
    }
    reader
        .join()
        .map_err(|_| anyhow::anyhow!("the stdout reader panicked"))?;
    first.wait()?;
    match second {
        Ok(()) => println!(
            "PASS single instance: the second launch exited with 0 and the first kept running"
        ),
        Err(error) => {
            println!("FAIL single instance: {error:#}");
            failed.push("single-instance");
        }
    }
    Ok(text)
}

const STARTUP_LIMIT: std::time::Duration = std::time::Duration::from_secs(90);
const SECOND_LAUNCH_LIMIT: std::time::Duration = std::time::Duration::from_secs(20);

fn second_launch(app: &Command) -> Result<()> {
    let mut second = Command::new(app.get_program());
    second.args(app.get_args()).stdout(Stdio::piped());
    let mut child = second
        .spawn()
        .context("could not start the second launch")?;
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() > SECOND_LAUNCH_LIMIT {
            let _ = child.kill();
            bail!("the second launch was still running after {SECOND_LAUNCH_LIMIT:?}");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let mut printed = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        std::io::Read::read_to_string(&mut stdout, &mut printed)?;
    }
    if !status.success() {
        bail!("the second launch returned {status}");
    }
    if printed.lines().any(|line| line.starts_with("STARTED ")) {
        bail!("the second launch started its own app instead of handing over: {printed}");
    }
    Ok(())
}

/// 远程 kxed 在 stdin 关闭时停机；就绪行是 `READY <地址>`。
fn start_remote(bin: &std::path::Path, hide_local: bool) -> Result<(std::process::Child, String)> {
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))?
        .local_addr()?
        .port();
    let mut command = Command::new(bin.join("remote"));
    command
        .arg(port.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    if hide_local {
        command.arg("--hide-local");
    }
    let mut child = command
        .spawn()
        .context("could not start the example remote")?;
    let stdout = child
        .stdout
        .take()
        .context("the example remote has no stdout")?;
    let mut line = String::new();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(stdout), &mut line)?;
    let Some(address) = line.trim().strip_prefix("READY ") else {
        let _ = child.kill();
        bail!("the example remote did not become ready: {line:?}");
    };
    Ok((child, address.to_owned()))
}

fn commands() -> [&'static [&'static str]; 4] {
    [
        &["fmt", "--all", "--", "--check"],
        &[
            "clippy",
            "--locked",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
        &["test", "--locked", "--workspace"],
        &["deny", "--locked", "check", "advisories"],
    ]
}

#[cfg(test)]
mod tests {
    /// 根 `fmt`、clippy 与 test 都不进独立 workspace，`desktop-check` 自带这几项；advisory 不带 ignore。
    #[test]
    fn the_check_covers_format_lints_tests_and_advisories() {
        let commands = super::commands();
        assert_eq!(
            commands.map(|args| args[0]),
            ["fmt", "clippy", "test", "deny"]
        );
        assert_eq!(commands[3], ["deny", "--locked", "check", "advisories"]);
        assert!(commands.iter().all(|args| !args.contains(&"--ignore")));
    }

    /// 三种配置读的是同一份 `tauri.conf.json`，所以它的 CSP 非 null 就覆盖三种配置。
    #[test]
    fn the_example_ships_a_real_csp_and_null_is_rejected() {
        super::example_csp(&crate::support::workspace_root()).unwrap();
        assert!(super::check_csp(&serde_json::Value::Null).is_err());
        assert!(super::check_csp(&serde_json::json!("default-src 'self'")).is_err());
    }

    /// 示例的 `minimumSystemVersion` 要声明 macOS 14 以上，缺失或更低都拒绝。
    #[test]
    fn the_example_declares_macos_14_as_the_minimum() {
        assert!(super::check_minimum_system(&serde_json::json!("14.0")).is_ok());
        assert!(super::check_minimum_system(&serde_json::json!("15.2")).is_ok());
        assert!(super::check_minimum_system(&serde_json::json!("13.5")).is_err());
        assert!(super::check_minimum_system(&serde_json::Value::Null).is_err());
    }
}
