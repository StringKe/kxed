//! 嵌入 kxed 与 Tauri 共用 Tauri 的 tokio runtime，不用 `#[kxed::main]`。退出路径必须显式 shutdown：
//! `Running` 的 `Drop` 只有当前线程带 tokio Handle 时才优雅停机。

use crate::desktop::{Desktop, DesktopOptions};
use crate::keychain::Keychain;
use kxed::app::Running;
use kxed::config::ConfigLoader;
use kxed::App;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::Path;
use std::sync::Mutex;
use tauri::{AppHandle, ExitRequestApi, Manager, Runtime};

/// 端口写在这个文件里，下次启动复用：Livecell 的主题与侧栏开合存在按 origin 隔离的 localStorage 里。
const PORT_FILE: &str = "kxed-port";

/// Tauri 管理的嵌入进程句柄，退出时取走一次。
pub struct Embedded {
    running: Mutex<Option<Running>>,
    url: String,
    recheck: tauri::async_runtime::JoinHandle<()>,
}

impl Drop for Embedded {
    fn drop(&mut self) {
        self.recheck.abort();
    }
}

impl Embedded {
    /// sd 页面加载的地址，形如 `http://127.0.0.1:41023`。
    pub fn url(&self) -> &str {
        &self.url
    }
}

/// 在 `Builder::setup` 里调用：`tauri::async_runtime::block_on(start_embedded(app, handle, keychain, options))`。
/// 固定只绑 127.0.0.1 的稳定端口，Task 存储放进 `app_local_data_dir`，cookie 缺省不带 Secure，再从钥匙串恢复登录。
/// 进程内只能有一个 `App`，重复启动由 `tauri-plugin-single-instance` 之类的系统层单实例限制。
pub async fn start_embedded<R: Runtime>(
    app: App,
    handle: &AppHandle<R>,
    keychain: Keychain,
    options: DesktopOptions,
) -> Result<Desktop, String> {
    let dir = handle
        .path()
        .app_local_data_dir()
        .map_err(|error| format!("kxed-tauri: no app_local_data_dir: {error}"))?;
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("kxed-tauri: cannot create {}: {error}", dir.display()))?;
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, stable_port(&dir)?));
    let running = app
        .config(desktop_config(&dir)?)
        .http_bind(addr)
        .start()
        .await
        .map_err(|error| error.to_string())?;
    let desktop =
        Desktop::new(running.app(), keychain, options).map_err(|error| error.to_string())?;
    if let Err(error) = desktop.restore().await {
        tracing::warn!(%error, "the saved sign-in could not be restored; the periodic recheck retries it, including the placement check, once the remote is reachable");
    }
    let recheck = desktop.spawn_recheck();
    handle.manage(desktop.clone());
    handle.manage(Embedded {
        running: Mutex::new(Some(running)),
        url: format!("http://{addr}"),
        recheck,
    });
    Ok(desktop)
}

/// 桌面 profile：WebKit 在 Safari 27 之前丢弃 http loopback 上的 Secure cookie，所以两处 cookie 缺省不带 Secure。
/// 只改 section 缺省，应用的配置照样能覆盖；没编入或没注册 Session、Livecell 的应用不受影响。
pub fn desktop_config(dir: &Path) -> Result<ConfigLoader, String> {
    let tasks = format!("sqlite://{}?mode=rwc", dir.join("tasks.sqlite").display());
    ConfigLoader::new()
        .with_section_default("session.cookie.secure", false)
        .and_then(|loader| loader.with_section_default("livecell.session_cookie.secure", false))
        .and_then(|loader| loader.with_default("tasks.storage.url", tasks))
        .map_err(|error| error.to_string())
}

/// 上次的端口仍可用就复用，被占用才换一个并记下。
pub fn stable_port(dir: &Path) -> Result<u16, String> {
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

/// 在 `RunEvent::ExitRequested` 里调用：先拦住退出，优雅停掉嵌入 kxed 后再 `exit(0)`；第二次进入时已无进程可停，直接放行。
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
