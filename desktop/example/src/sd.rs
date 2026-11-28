//! 嵌入 kxed 上的 sd 页面：两个窗口各用自己的页面句柄调用本机与远程 procedure，再把结果 POST 回 `/report`。
//! `/report` 从 `kxed_page` cookie 取出 label，证明句柄确实随这个窗口的请求到达。

use axum::http::HeaderMap;
use kxed::http::{get, post, Router};
use serde_json::Value;
use tauri::AppHandle;

pub const LABELS: [&str; 2] = ["sd-a", "sd-b"];

const PAGE: &str = r#"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8"><title>kxed sd page</title></head>
<body><pre id="log">running</pre>
<script>
const checks = []
const check = (name, ok, detail) => checks.push({ name, ok: Boolean(ok), detail })
async function rpc(name, credentials = 'same-origin') {
  const response = await fetch(`/_rpc/${name}`, { method: 'POST', credentials, headers: { 'content-type': 'application/json' }, body: 'null' })
  return { status: response.status, body: await response.json().catch(() => null) }
}
async function first() {
  check('page script cannot read the handle', !document.cookie.includes('kxed_page'), document.cookie)
  document.cookie = 'subject=mallory; path=/'
  const local = await rpc('desk.local.whoami')
  check('local procedure runs as the remote user', local.status === 200 && local.body === 'ann', local)
  const placed = await rpc('desk.local.where')
  check('local procedure runs in the desktop process', placed.status === 200 && placed.body === 'desktop', placed)
  const forwarded = await rpc('desk.whoami')
  check('remote procedure is forwarded with the keychain token', forwarded.status === 200 && forwarded.body === 'ann', forwarded)
  const bare = await rpc('desk.local.whoami', 'omit')
  check('without the handle the page is anonymous', bare.status === 401, bare)
}
async function second() {
  document.cookie = 'kxed_page=sd-a.00000000000000000000000000000000; path=/'
  const kept = await rpc('desk.local.whoami')
  check('after a reload the handle is still sent and a page-written kxed_page cannot replace it', kept.status === 200 && kept.body === 'ann', kept)
}
const saved = sessionStorage.getItem('kxed-first-pass')
const pass = saved === null ? first() : second()
pass.then(() => {
  if (saved === null) {
    sessionStorage.setItem('kxed-first-pass', JSON.stringify(checks))
    location.reload()
    return
  }
  checks.unshift(...JSON.parse(saved))
  return finish()
}).catch((error) => { check('sd page finished', false, String(error)); return finish() })
function finish() {
  document.getElementById('log').textContent = JSON.stringify(checks, null, 2)
  return fetch('/report', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(checks) })
}
</script></body></html>"#;

pub fn routes(router: &mut Router) {
    router.route("/", get(|| async { axum::response::Html(PAGE) }));
    router.route("/report", post(report));
}

async fn report(headers: HeaderMap, axum::Json(checks): axum::Json<Value>) -> &'static str {
    let label = headers
        .get_all(axum::http::header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|pair| {
            pair.trim()
                .strip_prefix(kxed_tauri::PAGE_COOKIE)?
                .strip_prefix('=')
        })
        .and_then(|value| value.rsplit_once('.'))
        .map(|(label, _)| label.to_owned())
        .unwrap_or_else(|| "sd-without-handle".to_owned());
    crate::report::record(&label, &checks);
    "ok"
}

pub const REMOTE_LABEL: &str = "sd-remote";

/// 纯远程模式：sd 窗口不经嵌入的 kxed，直接加载远程地址。导航在建窗后异步发生，所以轮询窗口地址。
pub async fn open_remote(handle: AppHandle, remote: String) {
    let window = match kxed_tauri::open_page(&handle, REMOTE_LABEL) {
        Ok(window) => window,
        Err(error) => {
            let failed = serde_json::json!([{ "name": "open_page", "ok": false, "detail": error }]);
            crate::report::record(REMOTE_LABEL, &failed);
            return;
        }
    };
    let mut loaded = String::new();
    for _ in 0..100 {
        loaded = window.url().map(|url| url.to_string()).unwrap_or_default();
        if loaded.starts_with(&remote) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let checks = serde_json::json!([{ "name": "sd window loads the remote address", "ok": loaded.starts_with(&remote), "detail": loaded }]);
    crate::report::record(REMOTE_LABEL, &checks);
}

pub fn open(handle: &AppHandle) {
    for label in LABELS {
        if let Err(error) = kxed_tauri::open_page(handle, label) {
            crate::report::record(
                label,
                &serde_json::json!([{ "name": "open_page", "ok": false, "detail": error }]),
            );
        }
    }
}
