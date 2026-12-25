//! 嵌入 kxed 与 Tauri 共用 tokio runtime：支持纯进程内 RPC（无 127.0.0.1 loopback HTTP 依赖）与按需 Livecell sd loopback（`#[cfg(desktop)]`）。

use crate::{Desktop, DesktopOptions, Keychain};
use kxed::App;
use kxed::app::Running;
use kxed::config::ConfigLoader;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::Mutex;
use tauri::{AppHandle, ExitRequestApi, Manager, Runtime};

#[cfg(desktop)]
const PORT_FILE: &str = "kxed-port";

/// Tauri 管理的嵌入进程句柄；纯 RPC 模式下 `loopback_url` 为 `None`，不暴露 sd loopback 页面。
pub struct Embedded {
    running: Mutex<Option<Running>>,
    loopback_url: Option<String>,
    recheck: tokio::task::JoinHandle<()>,
}

impl Drop for Embedded {
    fn drop(&mut self) {
        self.recheck.abort();
    }
}

impl Embedded {
    /// sd loopback 页面地址；纯进程内 RPC 模式未开启 loopback 时为 `None`。
    pub fn loopback_url(&self) -> Option<&str> {
        self.loopback_url.as_deref()
    }

    /// 兼容旧调用方的桌面地址访问（未开 loopback 时返回空串）。
    pub fn url(&self) -> &str {
        self.loopback_url.as_deref().unwrap_or("")
    }
}

/// 全平台纯进程内启动：直接基于 `AppCtx` + `procedure::Session::open` 执行本地契约，不依赖 loopback HTTP 与 `kxed-port`。
pub async fn start_in_process<R: Runtime>(
    app: App,
    handle: &AppHandle<R>,
    keychain: Keychain,
    options: DesktopOptions,
) -> Result<Desktop, String> {
    start_with_mode(app, handle, keychain, options, false).await
}

/// 桌面端启动（开启按需 Livecell sd loopback 端口与 `kxed-port` 持久化）；移动端请使用 [`start_in_process`]。
pub async fn start_embedded<R: Runtime>(
    app: App,
    handle: &AppHandle<R>,
    keychain: Keychain,
    options: DesktopOptions,
) -> Result<Desktop, String> {
    start_with_mode(app, handle, keychain, options, cfg!(desktop)).await
}

async fn start_with_mode<R: Runtime>(
    app: App,
    handle: &AppHandle<R>,
    keychain: Keychain,
    options: DesktopOptions,
    enable_loopback: bool,
) -> Result<Desktop, String> {
    let dir = handle
        .path()
        .app_local_data_dir()
        .map_err(|error| format!("kxed-tauri: no app_local_data_dir: {error}"))?;
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("kxed-tauri: cannot create {}: {error}", dir.display()))?;
    let port = resolve_loopback_port(&dir, enable_loopback)?;
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let running = app
        .config(desktop_config(&dir)?)
        .http_bind(addr)
        .start()
        .await
        .map_err(|error| error.to_string())?;
    let loopback_url = enable_loopback.then(|| format!("http://{}", running.http_addr()));
    let desktop =
        Desktop::new(running.app(), keychain, options).map_err(|error| error.to_string())?;
    if let Err(error) = desktop.restore().await {
        tracing::warn!(%error, "the saved sign-in could not be restored; the periodic recheck retries it once the remote is reachable");
    }
    let recheck = desktop.spawn_recheck();
    handle.manage(desktop.clone());
    handle.manage(Embedded {
        running: Mutex::new(Some(running)),
        loopback_url,
        recheck,
    });
    Ok(desktop)
}

#[cfg(desktop)]
fn resolve_loopback_port(dir: &Path, enable_loopback: bool) -> Result<u16, String> {
    if enable_loopback {
        stable_port(dir)
    } else {
        Ok(0)
    }
}

#[cfg(not(desktop))]
fn resolve_loopback_port(_dir: &Path, _enable_loopback: bool) -> Result<u16, String> {
    Ok(0)
}

pub fn desktop_config(dir: &Path) -> Result<ConfigLoader, String> {
    let tasks = format!("sqlite://{}?mode=rwc", dir.join("tasks.sqlite").display());
    ConfigLoader::new()
        .with_section_default("session.cookie.secure", false)
        .and_then(|loader| loader.with_section_default("livecell.session_cookie.secure", false))
        .and_then(|loader| loader.with_default("tasks.storage.url", tasks))
        .map_err(|error| error.to_string())
}

#[cfg(desktop)]
pub fn stable_port(dir: &Path) -> Result<u16, String> {
    use std::net::TcpListener;
    let file = dir.join(PORT_FILE);
    let saved = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| text.trim().parse::<u16>().ok());
    if let Some(port) = saved.filter(|port| TcpListener::bind((Ipv4Addr::LOCALHOST, *port)).is_ok())
    {
        return Ok(port);
    }
    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .and_then(|probe| probe.local_addr())
        .map_err(|error| format!("kxed-tauri: no free loopback port: {error}"))?
        .port();
    std::fs::write(&file, port.to_string())
        .map_err(|error| format!("kxed-tauri: cannot write {}: {error}", file.display()))?;
    Ok(port)
}

pub fn exit_requested<R: Runtime>(handle: &AppHandle<R>, api: &ExitRequestApi) {
    let running = handle.try_state::<Embedded>().and_then(|embedded| {
        embedded.recheck.abort();
        embedded
            .running
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    });
    let Some(running) = running else { return };
    api.prevent_exit();
    let handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(error) = running.shutdown().await {
            tracing::error!(%error, "the embedded kxed did not shut down cleanly");
        }
        handle.exit(0);
    });
}
