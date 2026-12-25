//! 同窗多 WebView 子应用容器管理：独立 `SubAppRouter` 校验、冻结 `window.$kxedSubApp` 脚本生成与子 WebView 生命周期回收。

use crate::ipc::IpcInbound;
use kxed_client_core::rejection;
use kxed_client_core::subapp::{SafeAreaInsets, SubAppBridgeScript, SubAppRouter};
use kxed_core::AppErr;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::sync::RwLock;

#[derive(Clone, Debug, PartialEq)]
pub struct SubAppBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug)]
pub struct SubAppChildSpec {
    pub app_id: String,
    pub url: String,
    pub csp: String,
    pub init_script: String,
    pub bounds: SubAppBounds,
    pub store_id: [u8; 16],
}

#[derive(Clone)]
pub struct WebviewSubAppManager {
    router: Arc<RwLock<SubAppRouter>>,
    active_ids: Arc<RwLock<BTreeMap<String, SubAppChildSpec>>>,
}

impl WebviewSubAppManager {
    pub fn new(router: SubAppRouter) -> Self {
        Self {
            router: Arc::new(RwLock::new(router)),
            active_ids: Arc::new(RwLock::new(BTreeMap::new())),
        }
    }

    pub fn router(&self) -> &Arc<RwLock<SubAppRouter>> {
        &self.router
    }

    pub async fn prepare_child(
        &self,
        app_id: &str,
        bounds: SubAppBounds,
        safe_area: &SafeAreaInsets,
        platform_send_expr: &str,
    ) -> Result<SubAppChildSpec, AppErr> {
        let router = self.router.read().await;
        let acl = router.is_allowed_open(app_id)?;
        let meta = acl.metadata();
        let init_script = SubAppBridgeScript::generate(meta, safe_area, platform_send_expr);
        let store_id = *uuid::Uuid::new_v4().as_bytes();
        let spec = SubAppChildSpec {
            app_id: app_id.to_owned(),
            url: format!("kxed-app://subapp-{app_id}/{}", meta.entry),
            csp: acl.strict_csp(),
            init_script,
            bounds,
            store_id,
        };
        self.active_ids
            .write()
            .await
            .insert(app_id.to_owned(), spec.clone());
        Ok(spec)
    }

    pub async fn close_child(&self, app_id: &str) -> bool {
        self.active_ids.write().await.remove(app_id).is_some()
    }

    pub async fn active_count(&self) -> usize {
        self.active_ids.read().await.len()
    }

    /// 处理来自子 WebView 隔离通道的 `kxed_sub_rpc` 请求，严格校验 `appId` 匹配与 ACL 权限。
    pub async fn dispatch_subapp_ipc(&self, expected_app_id: &str, raw_json: &str) -> String {
        let msg: Result<IpcInbound, _> = serde_json::from_str(raw_json);
        let Ok(IpcInbound::SubCall {
            call_id,
            app_id,
            name,
            input,
        }) = msg
        else {
            let err = rejection(AppErr::forbidden().with_code("subapp_invalid_ipc"));
            return dispatch_sub_script(json!({ "type": "reject", "callId": "", "error": err }));
        };
        if app_id != expected_app_id {
            let err = rejection(AppErr::forbidden().with_code("subapp_id_mismatch"));
            return dispatch_sub_script(
                json!({ "type": "reject", "callId": call_id, "error": err }),
            );
        }
        let router = self.router.read().await;
        let payload = match router.call(&app_id, &name, input).await {
            Ok(outcome) => json!({ "type": "resolve", "callId": call_id, "result": outcome.value }),
            Err(err) => json!({ "type": "reject", "callId": call_id, "error": rejection(err) }),
        };
        dispatch_sub_script(payload)
    }
}

fn dispatch_sub_script(payload: Value) -> String {
    format!(
        "window.$kxedSubApp && window.$kxedSubApp.__dispatch({});",
        payload
    )
}
