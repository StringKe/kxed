//! 页面交回的检查结果：主窗口经一次被拦下的导航交回，sd 窗口经嵌入 kxed 的 `/report`。每条打印一行，全部到齐后退出。

use crate::Mode;
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Manager, Url};

const REPORT_HOST: &str = "report.invalid";

struct State {
    mode: &'static str,
    mixed: bool,
    pending: BTreeSet<String>,
    failed: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static HANDLE: OnceLock<AppHandle> = OnceLock::new();

pub fn expect(mode: Mode) {
    let mut pending = BTreeSet::from(["main".to_owned()]);
    match mode {
        Mode::Mixed => pending.extend(crate::sd::LABELS.map(str::to_owned)),
        Mode::Remote => {
            pending.insert(crate::sd::REMOTE_LABEL.to_owned());
        }
        Mode::Local => {}
    }
    *lock() = Some(State {
        mode: mode.name(),
        mixed: mode == Mode::Mixed,
        pending,
        failed: false,
    });
}

pub fn keep(handle: AppHandle) {
    HANDLE.set(handle).ok();
}

fn lock() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 主窗口导航到 `https://report.invalid/?from=main&checks=..` 交回结果；这次导航被拦下，其余导航放行。
pub fn from_main(url: &Url) -> bool {
    if url.host_str() != Some(REPORT_HOST) {
        return true;
    }
    let checks = url
        .query_pairs()
        .find(|(key, _)| key == "checks")
        .and_then(|(_, value)| serde_json::from_str(&value).ok())
        .unwrap_or(Value::Null);
    let mixed = record("main", &checks);
    let Some(handle) = HANDLE.get().cloned() else {
        return false;
    };
    let remote = handle
        .try_state::<kxed_tauri::Desktop>()
        .and_then(|desktop| desktop.remote_page());
    match remote {
        Some(remote) => {
            tauri::async_runtime::spawn(crate::sd::open_remote(handle, remote));
        }
        None if mixed => {
            tauri::async_runtime::spawn(async move { crate::sd::open(&handle) });
        }
        None => {}
    }
    false
}

/// 返回是否为混合模式，主窗口据此在登录之后再开 sd 窗口。
pub fn record(from: &str, checks: &Value) -> bool {
    let mut guard = lock();
    let Some(state) = guard.as_mut() else {
        return false;
    };
    let listed = checks.as_array().cloned().unwrap_or_default();
    if listed.is_empty() {
        state.failed = true;
        println!("FAIL {} {from} no checks reported: {checks}", state.mode);
    }
    for check in listed {
        let ok = check["ok"].as_bool() == Some(true);
        state.failed |= !ok;
        let verdict = if ok { "PASS" } else { "FAIL" };
        println!(
            "{verdict} {} {from} {} {}",
            state.mode,
            check["name"].as_str().unwrap_or("?"),
            check["detail"]
        );
    }
    if !state.pending.remove(from) {
        state.failed = true;
        println!(
            "FAIL {} {from} reported twice or was not expected",
            state.mode
        );
    }
    if state.pending.is_empty() {
        let verdict = if state.failed { "FAIL" } else { "PASS" };
        println!("RESULT {verdict} {}", state.mode);
        finish();
    }
    state.mixed
}

pub fn timeout() {
    if let Some(state) = lock().as_ref() {
        println!(
            "RESULT FAIL {} timed out waiting for {:?}",
            state.mode, state.pending
        );
    }
    finish();
}

fn finish() {
    if let Some(handle) = HANDLE.get() {
        handle.exit(0);
    }
}
