//! Tauri 子应用安全容器：独立 `TauriSubAppState` 路由 `kxed_sub_rpc`、窗口/存储隔离与 `atDocumentStart` 冻结脚本注入。

use kxed_client_core::subapp::{SafeAreaInsets, SubAppBridgeScript, SubAppRouter};
use kxed_core::AppErr;
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::RwLock;

#[derive(Clone)]
pub struct TauriSubAppState {
    router: Arc<RwLock<SubAppRouter>>,
}

impl TauriSubAppState {
    pub fn new(router: SubAppRouter) -> Self {
        Self {
            router: Arc::new(RwLock::new(router)),
        }
    }

    pub fn router(&self) -> &Arc<RwLock<SubAppRouter>> {
        &self.router
    }

    pub async fn call_from_webview(
        &self,
        webview_label: &str,
        app_id: &str,
        procedure: &str,
        input: Value,
    ) -> Result<Value, AppErr> {
        let expected_label = format!("subapp-{app_id}");
        if webview_label != expected_label {
            return Err(AppErr::forbidden().with_code("subapp_label_mismatch"));
        }
        let guard = self.router.read().await;
        let outcome = guard.call(app_id, procedure, input).await?;
        Ok(outcome.value)
    }
}

/// 移动端/桌面端通用的子应用启动规格（含冻结注入脚本与受限 CSP）。
#[derive(Clone, Debug)]
pub struct SubAppLaunchSpec {
    pub label: String,
    pub app_id: String,
    pub url: String,
    pub csp: String,
    pub init_script: String,
}

pub fn prepare_subapp_launch(
    router: &SubAppRouter,
    app_id: &str,
    safe_area: &SafeAreaInsets,
) -> Result<SubAppLaunchSpec, AppErr> {
    let acl = router.is_allowed_open(app_id)?;
    let meta = acl.metadata();
    let label = format!("subapp-{app_id}");
    let transport_expr = "function(m){if(window.__TAURI_INTERNALS__){window.__TAURI_INTERNALS__.invoke('kxed_sub_rpc',{appId:m.appId,name:m.name,input:m.input}).then(function(r){window.$kxedSubApp.__dispatch({type:'resolve',callId:m.callId,result:r});},function(e){window.$kxedSubApp.__dispatch({type:'reject',callId:m.callId,error:e});});}}";
    let init_script = SubAppBridgeScript::generate(meta, safe_area, transport_expr);
    let url = format!("kxed-app://subapp-{app_id}/{}", meta.entry);
    Ok(SubAppLaunchSpec {
        label,
        app_id: app_id.to_owned(),
        url,
        csp: acl.strict_csp(),
        init_script,
    })
}

#[cfg(desktop)]
pub fn open_subapp_window<R: tauri::Runtime>(
    handle: &tauri::AppHandle<R>,
    router: &SubAppRouter,
    app_id: &str,
) -> Result<tauri::WebviewWindow<R>, String> {
    use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
    let spec = prepare_subapp_launch(router, app_id, &SafeAreaInsets::default())
        .map_err(|err| err.to_string())?;
    let dir = handle
        .path()
        .app_local_data_dir()
        .map_err(|err| format!("kxed-tauri: no app_local_data_dir: {err}"))?
        .join("subapps")
        .join(&spec.app_id);
    std::fs::create_dir_all(&dir)
        .map_err(|err| format!("kxed-tauri: cannot create {}: {err}", dir.display()))?;
    let url: tauri::Url = spec.url.parse().map_err(|err| format!("{err}"))?;
    WebviewWindowBuilder::new(handle, &spec.label, WebviewUrl::External(url))
        .data_directory(dir)
        .initialization_script(&spec.init_script)
        .build()
        .map_err(|err| err.to_string())
}
