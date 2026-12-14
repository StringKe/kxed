//! `#[cfg(desktop)]` 专属 Livecell sd loopback 窗口管理：按窗口 label 隔离数据存储并签发 `kxed_page` HttpOnly 句柄。

use crate::{Desktop, Embedded, PAGE_COOKIE};
use std::path::Path;
use tauri::webview::{Cookie, WebviewWindowBuilder};
use tauri::{AppHandle, Manager, Runtime, WebviewUrl, WebviewWindow};

const STORES: &str = "webviews";

pub fn open_page<R: Runtime>(
    handle: &AppHandle<R>,
    label: &str,
) -> Result<WebviewWindow<R>, String> {
    let embedded = handle
        .try_state::<Embedded>()
        .ok_or("kxed-tauri: start_embedded has not run")?;
    let desktop = handle.try_state::<Desktop>();
    let remote = desktop.as_ref().and_then(|desktop| desktop.remote_page());
    let local_loopback = embedded.loopback_url();
    let target = remote
        .as_deref()
        .or(local_loopback)
        .ok_or("kxed-tauri: open_page requires desktop loopback; start with start_embedded")?;
    let url: tauri::Url = target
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

fn store_name(label: &str) -> String {
    label.bytes().map(|byte| format!("{byte:02x}")).collect()
}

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
    Ok(builder.profile_identifier(id.into_bytes()))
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
    #[test]
    fn systems_without_per_window_stores_are_refused() {
        assert!(super::require_store_isolation(13).is_err());
        assert!(super::require_store_isolation(14).is_ok());
        assert!(super::require_store_isolation(27).is_ok());
    }
}
