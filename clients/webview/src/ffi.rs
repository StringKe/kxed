//! 移动端 C-ABI / UniFFI 核心导出边界：零本地 HTTP 端口，进程内直调 `ClientHost` 与 `OtaManager`。

#![allow(unsafe_code)]

use crate::capability::HostCapabilityRegistry;
use crate::ipc::{IpcDispatcher, IpcOutbound};
use crate::protocol::serve_webview_request;
use kxed_client_core::ota::{OtaConfig, OtaManager};
use kxed_client_core::{ClientHost, ClientOptions, Keychain};
use kxed_core::AppCtx;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// UniFFI / 原生极薄壳共享的统一客户端核句柄（零本地监听端口）。
pub struct KxedMobileCore {
    dispatcher: IpcDispatcher,
    ota: Arc<OtaManager>,
    rt: tokio::runtime::Runtime,
}

impl KxedMobileCore {
    pub fn new(
        ctx: &AppCtx,
        keychain: Keychain,
        options: ClientOptions,
        data_dir: PathBuf,
        ota_config: OtaConfig,
    ) -> Result<Self, String> {
        let host = ClientHost::new(ctx, keychain, options).map_err(|e| e.to_string())?;
        let ota = Arc::new(OtaManager::open(&data_dir, ota_config).map_err(|e| e.to_string())?);
        let dispatcher = IpcDispatcher::new(host, Some(ota.clone()), HostCapabilityRegistry::new());
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            dispatcher,
            ota,
            rt,
        })
    }

    pub fn ota(&self) -> &Arc<OtaManager> {
        &self.ota
    }

    pub async fn handle_ipc(&self, label: &str, origin: &str, raw_json: &str) -> Vec<IpcOutbound> {
        let out = Arc::new(Mutex::new(Vec::new()));
        let out_sink = out.clone();
        let sink: Arc<dyn Fn(IpcOutbound) -> bool + Send + Sync> = Arc::new(move |msg| {
            out_sink.lock().unwrap().push(msg);
            true
        });
        self.dispatcher
            .dispatch_raw(label, origin, raw_json, sink)
            .await;

        out.lock().unwrap().clone()
    }

    pub fn handle_ipc_sync(&self, label: &str, origin: &str, raw_json: &str) -> Vec<IpcOutbound> {
        self.rt.block_on(self.handle_ipc(label, origin, raw_json))
    }

    pub fn resolve_asset_response(&self, uri: &str) -> (u16, String, String, Vec<u8>) {
        let resp = serve_webview_request(&self.ota, uri);
        let status = resp.status().as_u16();
        let content_type = resp
            .headers()
            .get(http::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/octet-stream")
            .to_owned();
        let csp = resp
            .headers()
            .get("Content-Security-Policy")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        (status, content_type, csp, resp.into_body())
    }
}

#[repr(C)]
pub struct KxedCAssetResponse {
    pub status: u16,
    pub content_type: *mut c_char,
    pub csp: *mut c_char,
    pub data: *mut u8,
    pub len: usize,
}

/// 仅创建纯 OTA 资产与凭据核供 C-ABI 原生壳测试/启动检查。
/// # Safety
/// `data_dir`、`app_id`、`runtime_version`、`public_key_b64` 必须为有效 NUL 结尾 UTF-8 字符串指针。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kxed_webview_ota_create(
    data_dir: *const c_char,
    app_id: *const c_char,
    runtime_version: *const c_char,
    public_key_b64: *const c_char,
) -> *mut OtaManager {
    let read_str = |ptr: *const c_char| -> Option<String> {
        if ptr.is_null() {
            return None;
        }
        // SAFETY: 调用方保证 ptr 为有效 NUL 结尾 C 字符串。
        unsafe { CStr::from_ptr(ptr) }
            .to_str()
            .ok()
            .map(str::to_owned)
    };
    let (Some(dir), Some(id), Some(ver), Some(pk)) = (
        read_str(data_dir),
        read_str(app_id),
        read_str(runtime_version),
        read_str(public_key_b64),
    ) else {
        return std::ptr::null_mut();
    };
    let cfg = OtaConfig::new(id, ver, pk);
    match OtaManager::open(dir, cfg) {
        Ok(mgr) => Box::into_raw(Box::new(mgr)),
        Err(_) => std::ptr::null_mut(),
    }
}

/// # Safety
/// `ptr` 必须来自 `kxed_webview_ota_create` 且尚未释放。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kxed_webview_ota_free(ptr: *mut OtaManager) {
    if !ptr.is_null() {
        // SAFETY: 指针由 Box::into_raw 创建且仅在此处释放一次。
        drop(unsafe { Box::from_raw(ptr) });
    }
}

/// # Safety
/// `ptr` 为有效 `OtaManager` 指针，`uri` 为有效 NUL 结尾 UTF-8 字符串。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kxed_webview_ota_resolve_asset(
    ptr: *const OtaManager,
    uri: *const c_char,
) -> KxedCAssetResponse {
    if ptr.is_null() || uri.is_null() {
        return KxedCAssetResponse {
            status: 400,
            content_type: std::ptr::null_mut(),
            csp: std::ptr::null_mut(),
            data: std::ptr::null_mut(),
            len: 0,
        };
    }
    // SAFETY: 调用方保证指针有效。
    let mgr = unsafe { &*ptr };
    // SAFETY: 调用方保证 uri 为有效 C 字符串。
    let uri_str = unsafe { CStr::from_ptr(uri) }.to_str().unwrap_or("/");
    let resp = serve_webview_request(mgr, uri_str);
    let status = resp.status().as_u16();
    let ct = resp
        .headers()
        .get(http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream");
    let csp = resp
        .headers()
        .get("Content-Security-Policy")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let ct_c = CString::new(ct).unwrap_or_default().into_raw();
    let csp_c = CString::new(csp).unwrap_or_default().into_raw();
    let mut body = resp.into_body().into_boxed_slice();
    let len = body.len();
    let data = body.as_mut_ptr();
    std::mem::forget(body);
    KxedCAssetResponse {
        status,
        content_type: ct_c,
        csp: csp_c,
        data,
        len,
    }
}

/// # Safety
/// 释放 `kxed_webview_ota_resolve_asset` 返回的内存块。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kxed_webview_ota_free_asset(resp: KxedCAssetResponse) {
    if !resp.content_type.is_null() {
        // SAFETY: 由 CString::into_raw 分配。
        drop(unsafe { CString::from_raw(resp.content_type) });
    }
    if !resp.csp.is_null() {
        // SAFETY: 由 CString::into_raw 分配。
        drop(unsafe { CString::from_raw(resp.csp) });
    }
    if !resp.data.is_null() {
        // SAFETY: 由 Box<[u8]> 分配，长度严格匹配 len。
        let slice = unsafe { std::slice::from_raw_parts_mut(resp.data, resp.len) };
        drop(unsafe { Box::from_raw(slice as *mut [u8]) });
    }
}

/// # Safety
/// `ptr` 为有效 `OtaManager` 指针。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kxed_webview_ota_notify_ready(ptr: *const OtaManager) -> bool {
    if ptr.is_null() {
        return false;
    }
    // SAFETY: 调用方保证 ptr 有效。
    unsafe { &*ptr }.notify_ready().is_ok()
}
