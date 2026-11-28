//! procedure 客户端：先跑 TS 运行时包的 `vp check`、`vp test` 与 `vp run bundle`（再核对 `/_rpc/_client.js` 与已提交的一致），再起 `kxed-example-rpc-clients` 用 `rpc describe` 现场生成并编译各语言客户端对真实 `/_rpc` 跑 `clients/` 下的样例，同时经 `@redocly/cli lint` 检查同一进程的 `/openapi.json`。

mod java;
mod openapi;
mod php;

use crate::protocol::{self, http};
use crate::support::{
    self,
    process::{ensure_running, force_cleanup, stop_cleanly, ChildGuard},
};
use anyhow::{bail, ensure, Context, Result};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const CLIENT: &str = "crates/plugins/assets/rpc-ts/client";
const ASSETS: &str = "crates/runtime/assets/procedure";
const EXAMPLE: &str = "kxed-example-rpc-clients";

/// 一次运行的现场：示例 binary、生成物目录与服务地址。
pub(super) struct Site {
    pub root: PathBuf,
    pub binary: PathBuf,
    pub work: PathBuf,
    pub server_json: PathBuf,
    pub port: u16,
    pub base_url: String,
}

impl Site {
    /// 用示例 binary 跑一条离线命令，失败时带上 stderr。
    pub fn app(&self, args: &[&str]) -> Result<()> {
        support::run(
            Command::new(&self.binary)
                .current_dir(&self.work)
                .args(args),
        )
    }
}

pub fn run() -> Result<()> {
    if !cfg!(unix) {
        bail!("rpc-targets requires POSIX SIGTERM semantics");
    }
    let root = support::workspace_root();
    for args in [&["check"][..], &["test"], &["run", "bundle"]] {
        support::run(Command::new("vp").current_dir(root.join(CLIENT)).args(args))?;
    }
    super::assets::assets_clean(&root, ASSETS)?;
    support::run(
        Command::new("cargo")
            .current_dir(&root)
            .args(["build", "--locked", "-p", EXAMPLE]),
    )?;
    let binary = support::target_directory(&root)?
        .join("debug")
        .join(EXAMPLE);
    let temporary = tempfile::Builder::new()
        .prefix("kxed-rpc-targets-")
        .tempdir()?;
    let work = temporary.path().to_path_buf();
    let server_json = work.join("server.json");
    let described = support::output(
        Command::new(&binary)
            .current_dir(&work)
            .args(["rpc", "describe"]),
    )?;
    std::fs::write(&server_json, &described.stdout)?;
    let port = support::ports::Ports::new()?.tcp()?;
    let site = Site {
        root,
        binary,
        work,
        server_json,
        port,
        base_url: format!("http://127.0.0.1:{port}"),
    };
    serve(&site, port, |site| {
        java::run(site)?;
        php::run(site)?;
        openapi::run(site)
    })?;
    println!("PASS: TypeScript runtime, Java and PHP clients and OpenAPI against {EXAMPLE}");
    Ok(())
}

/// 起示例进程，等 `/_rpc/_client.js` 可达后跑 `body`，最后按 SIGTERM 正常退出；失败时打印进程日志末尾。
fn serve(site: &Site, port: u16, body: impl FnOnce(&Site) -> Result<()>) -> Result<()> {
    let log = site.work.join("server.log");
    let stdout = File::create(&log)?;
    let mut process = Command::new(&site.binary)
        .current_dir(&site.work)
        .env("KXED__SERVER__HTTP__BIND", format!("127.0.0.1:{port}"))
        .stdout(Stdio::from(stdout.try_clone()?))
        .stderr(Stdio::from(stdout))
        .spawn()
        .map(ChildGuard::new)
        .with_context(|| format!("could not launch {}", site.binary.display()))?;
    let result = (|| {
        protocol::retry("rpc-clients HTTP", Duration::from_secs(30), || {
            ensure_running(&mut process, EXAMPLE)?;
            let response = http::request_to(
                "127.0.0.1",
                port,
                "127.0.0.1",
                "GET",
                "/_rpc/_client.js",
                None,
            )?;
            ensure!(
                response.status == 200,
                "/_rpc/_client.js returned {}",
                response.status
            );
            Ok(())
        })?;
        body(site)?;
        ensure_running(&mut process, EXAMPLE)?;
        stop_cleanly(&mut process, Duration::from_secs(20))
    })();
    if let Err(error) = result {
        force_cleanup(&mut process);
        eprintln!("{}", support::failure_log_tail(&log));
        return Err(error);
    }
    Ok(())
}

/// 依赖 jar 缓存在 `target/rpc-targets/<语言>/`，校验值不符时重新下载；`artifacts` 是 `(Maven 路径, sha256)`。
pub(super) fn fetch(root: &Path, language: &str, artifacts: &[(&str, &str)]) -> Result<PathBuf> {
    use sha2::{Digest, Sha256};
    let directory = support::target_directory(root)?
        .join("rpc-targets")
        .join(language);
    std::fs::create_dir_all(&directory)?;
    for (path, expected) in artifacts {
        let file = directory.join(path.rsplit('/').next().unwrap_or(path));
        let current = std::fs::read(&file)
            .map(|bytes| const_hex::encode(Sha256::digest(bytes)))
            .unwrap_or_default();
        if current != *expected {
            support::run(
                Command::new("curl")
                    .args(["-fsSL", "-o"])
                    .arg(&file)
                    .arg(format!("https://repo1.maven.org/maven2/{path}")),
            )?;
            let downloaded = const_hex::encode(Sha256::digest(std::fs::read(&file)?));
            ensure!(
                downloaded == *expected,
                "{} has sha256 {downloaded}, expected {expected}",
                file.display()
            );
        }
    }
    Ok(directory)
}
