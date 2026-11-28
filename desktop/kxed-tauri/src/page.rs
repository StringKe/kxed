//! 混合模式下 sd loopback 页面的身份载体：每个 webview 一个进程内随机句柄，放在只属于该 webview 数据存储的 HttpOnly cookie 里。
//! 嵌入 kxed 凭句柄找到远程快照，`Credential` 的四个字段全部取自快照；页面自己的 cookie、脚本与 input 都不参与。

use crate::desktop::Desktop;
use crate::embedded::Embedded;
use crate::snapshot::Session;
use axum::extract::Request;
use axum::http::header::COOKIE;
use axum::http::HeaderMap;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use kxed_core::{AppErr, GuardName, RequestContext, StatusCode};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, RwLock};
use tauri::webview::{Cookie, WebviewWindowBuilder};
use tauri::{AppHandle, Manager, Runtime, WebviewUrl, WebviewWindow};

/// cookie 值是 `<label>.<句柄>`；句柄是 32 位十六进制，不含 `.`。
pub const PAGE_COOKIE: &str = "kxed_page";

const STORES: &str = "webviews";

/// 签发给各 webview 的句柄（`label -> 句柄`）。进程重启后全部作废；同一 label 重新签发时前序句柄立即失效。
#[derive(Default)]
pub struct PageSessions {
    issued: RwLock<HashMap<String, Arc<str>>>,
}

impl PageSessions {
    /// 返回写进 cookie 的值。
    pub fn issue(&self, label: &str) -> String {
        let handle: Arc<str> = Arc::from(uuid::Uuid::new_v4().simple().to_string());
        let value = format!("{label}.{handle}");
        self.issued
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(label.to_owned(), handle);
        value
    }

    /// 关窗时调用，之后该句柄与伪造的一样返回 401。
    pub fn revoke(&self, label: &str) {
        self.issued
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(label);
    }

    /// 句柄必须是签发给 cookie 里写的那个 label 的：拿 A 窗口的句柄冒充 B 窗口不成立。
    pub fn admits(&self, value: &str) -> bool {
        let Some((label, handle)) = value.rsplit_once('.') else {
            return false;
        };
        self.issued
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(label)
            .is_some_and(|issued| **issued == *handle)
    }
}

fn page_cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(PAGE_COOKIE)?.strip_prefix('='))
}

/// `HttpStage::Authentication` 上的中间件，同时套在 HTTP 与 WebSocket 两张图上，`/_rpc` 与 `/_livecell` 共用。
/// 没有句柄的请求按匿名放行；句柄不认得是 401；快照过期或未登录时同样匿名，需要身份的 procedure 自己返回 401。
pub(crate) async fn authenticate(
    pages: Arc<PageSessions>,
    session: Arc<Session>,
    trusted: Arc<BTreeSet<GuardName>>,
    request: Request,
    next: Next,
) -> Response {
    let Some(value) = page_cookie(request.headers()) else {
        return next.run(request).await;
    };
    if !pages.admits(value) {
        return AppErr::unauthorized().into_response();
    }
    if let Some(credential) = session.credential() {
        let identity = match session.resolve(&trusted, &credential) {
            Ok(identity) => Some(identity),
            Err(error) if error.status() == StatusCode::UNAUTHORIZED => None,
            Err(error) => return error.into_response(),
        };
        if let Some(identity) = identity {
            let Some(context) = request.extensions().get::<RequestContext>() else {
                return AppErr::internal("the request has no RequestContext").into_response();
            };
            if let Err(error) = context.set_identity(Arc::new(identity)) {
                return AppErr::internal(error).into_response();
            }
        }
    }
    next.run(request).await
}

/// 打开 sd 窗口。每个 label 用自己的数据存储，cookie 不跨窗口共享；
/// 混合模式下先写入本窗口的句柄再导航，首个文档请求就带上它。纯本机模式只导航，身份走 `AuthPlugin` 的 cookie 会话；
/// 纯远程模式直接导航到 `rpc.remote`，页面与登录态都在远程，本机嵌入的 kxed 不参与。
pub fn open_page<R: Runtime>(
    handle: &AppHandle<R>,
    label: &str,
) -> Result<WebviewWindow<R>, String> {
    let embedded = handle
        .try_state::<Embedded>()
        .ok_or("kxed-tauri: start_embedded has not run")?;
    let desktop = handle.try_state::<Desktop>();
    let remote = desktop.as_ref().and_then(|desktop| desktop.remote_page());
    let url: tauri::Url = remote
        .as_deref()
        .unwrap_or_else(|| embedded.url())
        .parse()
        .map_err(|error| format!("kxed-tauri: {error}"))?;
    let blank = WebviewUrl::External(
        "about:blank"
            .parse()
            .map_err(|error| format!("kxed-tauri: {error}"))?,
    );
    let dir = handle
        .path()
        .app_local_data_dir()
        .map_err(|error| format!("kxed-tauri: no app_local_data_dir: {error}"))?
        .join(STORES)
        .join(store_name(label));
    let builder = WebviewWindowBuilder::new(handle, label, blank).data_directory(dir.clone());
    let window = isolate(builder, &dir)?
        .build()
        .map_err(|error| error.to_string())?;
    let pages = desktop
        .as_ref()
        .filter(|_| remote.is_none())
        .and_then(|desktop| desktop.pages());
    if let Some(pages) = pages {
        let host = url.host_str().unwrap_or("127.0.0.1").to_owned();
        let cookie = Cookie::build((PAGE_COOKIE, pages.issue(label)))
            .domain(host)
            .path("/")
            .http_only(true)
            .same_site(tauri::webview::cookie::SameSite::Strict)
            .build();
        window
            .set_cookie(cookie)
            .map_err(|error| error.to_string())?;
    }
    window.navigate(url).map_err(|error| error.to_string())?;
    Ok(window)
}

/// label 可含 `/` 与 `:`，按字节十六进制作目录名。
fn store_name(label: &str) -> String {
    label.bytes().map(|byte| format!("{byte:02x}")).collect()
}

/// `data_store_identifier` 在 macOS 14 起才生效，更早的系统上 wry 退回共享的默认存储，各窗口的页面句柄会互相覆盖。
#[cfg(target_os = "macos")]
const MIN_MACOS_MAJOR: isize = 14;

#[cfg(target_os = "macos")]
fn require_store_isolation(major: isize) -> Result<(), String> {
    if major >= MIN_MACOS_MAJOR {
        return Ok(());
    }
    Err(format!(
        "kxed-tauri: open_page needs macOS {MIN_MACOS_MAJOR} or later for a per-window data store, this system is macOS {major}"
    ))
}

/// WKWebView 没有 data_directory，按 label 持久化一个 16 字节的数据存储标识，localStorage 跨启动保留；低于 macOS 14 时拒绝开窗。
#[cfg(target_os = "macos")]
fn isolate<'a, R: Runtime, M: Manager<R>>(
    builder: WebviewWindowBuilder<'a, R, M>,
    dir: &Path,
) -> Result<WebviewWindowBuilder<'a, R, M>, String> {
    let version = objc2_foundation::NSProcessInfo::processInfo().operatingSystemVersion();
    require_store_isolation(version.majorVersion)?;
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("kxed-tauri: cannot create {}: {error}", dir.display()))?;
    let file = dir.join("store-id");
    let saved = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| uuid::Uuid::parse_str(text.trim()).ok());
    let id = match saved {
        Some(id) => id,
        None => {
            let id = uuid::Uuid::new_v4();
            std::fs::write(&file, id.to_string())
                .map_err(|error| format!("kxed-tauri: cannot write {}: {error}", file.display()))?;
            id
        }
    };
    Ok(builder.data_store_identifier(id.into_bytes()))
}

#[cfg(not(target_os = "macos"))]
fn isolate<'a, R: Runtime, M: Manager<R>>(
    builder: WebviewWindowBuilder<'a, R, M>,
    _dir: &Path,
) -> Result<WebviewWindowBuilder<'a, R, M>, String> {
    Ok(builder)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    /// 低于 macOS 14 的系统必须被拒绝：wry 在那里退回共享存储，句柄会跨窗口覆盖。
    #[test]
    fn systems_without_per_window_stores_are_refused() {
        assert!(super::require_store_isolation(13).is_err());
        assert!(super::require_store_isolation(14).is_ok());
        assert!(super::require_store_isolation(27).is_ok());
    }
}
